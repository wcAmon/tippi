use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State as AxState};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Json;
use axum::Router;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::broadcast;
use tower_http::services::ServeDir;

use crate::events::{EventSink, ServerEvent, WsSink};
use crate::state::AppState;

/// Entry point for headless mode (`tippi serve`).
pub async fn serve_main(port: u16) {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("tippi=info")),
        )
        .try_init();

    let (tx, _) = broadcast::channel::<ServerEvent>(256);
    let sink: Arc<dyn EventSink> = Arc::new(WsSink(tx.clone()));

    let state = Arc::new(AppState::new());
    state.set_events(sink).await;
    state.boot().await;

    let app = router(state, tx);

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    tracing::info!(%addr, "tippi serve listening");
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

pub fn router(state: Arc<AppState>, tx: broadcast::Sender<ServerEvent>) -> Router {
    let spa_dir = spa_path();

    Router::new()
        .route("/api/cmd/{name}", axum::routing::post(cmd_handler))
        .route("/api/ws", get(ws_handler))
        .route("/api/file", get(file_handler))
        .layer(axum::Extension(tx))
        .with_state(state.clone())
        .fallback_service(ServeDir::new(&spa_dir).append_index_html_on_directories(true))
}

fn spa_path() -> PathBuf {
    let from_cwd = std::env::current_dir().unwrap_or_default().join("dist");
    if from_cwd.join("index.html").exists() {
        return from_cwd;
    }
    let from_exe = std::env::current_exe()
        .unwrap_or_default()
        .parent()
        .unwrap_or(std::path::Path::new("."))
        .join("dist");
    if from_exe.join("index.html").exists() {
        return from_exe;
    }
    from_cwd
}

#[derive(Deserialize)]
struct FileQuery {
    path: String,
}

async fn file_handler(
    Query(q): Query<FileQuery>,
    AxState(_state): AxState<Arc<AppState>>,
) -> impl IntoResponse {
    let path = std::path::Path::new(&q.path);
    if !path.is_absolute() || !path.is_file() {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    match tokio::fs::read(path).await {
        Ok(data) => {
            let mime = mime_guess::from_path(path)
                .first_or_octet_stream()
                .to_string();
            ([(axum::http::header::CONTENT_TYPE, mime)], data).into_response()
        }
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "read error").into_response(),
    }
}

async fn cmd_handler(
    Path(name): Path<String>,
    AxState(state): AxState<Arc<AppState>>,
    body: Bytes,
) -> impl IntoResponse {
    let payload: Value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap_or(Value::Null)
    };
    let args = payload.get("args").cloned().unwrap_or(Value::Null);

    match dispatch(&name, &state, &payload, &args).await {
        Ok(result) => Json(result).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}

async fn dispatch(
    name: &str,
    state: &Arc<AppState>,
    payload: &Value,
    args: &Value,
) -> Result<Value, String> {
    macro_rules! de {
        ($t:ty, $v:expr) => {
            serde_json::from_value::<$t>($v.clone()).map_err(|e| format!("bad args: {e}"))?
        };
    }

    let result: Value = match name {
        // ── Simple commands ─────────────────────────────────────────────────────

        "chat_history" => {
            let turns = state.chat.turns.read().await.clone();
            serde_json::to_value(turns).unwrap_or(json!([]))
        }

        "chat_clear" => {
            *state.chat.session_id.write().await = uuid::Uuid::new_v4().to_string();
            state.chat.turns.write().await.clear();
            crate::chat::save_session(state).await;
            Value::Null
        }

        "mlx_status" => {
            let status = state.mlx.status().await;
            serde_json::to_value(status).unwrap_or(Value::Null)
        }

        "capabilities_get" => {
            let caps = state.capabilities.read().await.clone();
            serde_json::to_value(caps).unwrap_or(Value::Null)
        }

        "capabilities_refresh" => {
            let caps = crate::delegate::detect_all().await;
            *state.capabilities.write().await = caps.clone();
            serde_json::to_value(caps).unwrap_or(Value::Null)
        }

        "config_get" => {
            let cfg = state.config.read().await.clone();
            serde_json::to_value(cfg).unwrap_or(Value::Null)
        }

        "config_set" => {
            let config: crate::config::Config =
                serde_json::from_value(
                    payload.get("config").cloned().unwrap_or(Value::Null),
                )
                .map_err(|e| format!("bad config: {e}"))?;
            let data_dir = state.data_dir.clone();
            {
                let mut current = state.config.write().await;
                *current = config.clone();
            }
            let to_save = config;
            tokio::task::spawn_blocking(move || to_save.save(&data_dir))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Value::Null
        }

        "pty_list" => {
            let sessions = state.pty.list().await;
            serde_json::to_value(sessions).unwrap_or(json!([]))
        }

        // ── Medium commands ─────────────────────────────────────────────────────

        "chat_send" => {
            let a = de!(crate::chat::ChatSendArgs, args);
            let turn = crate::chat::chat_send_inner(state, a).await?;
            serde_json::to_value(turn).unwrap_or(Value::Null)
        }

        "screenshot_response" => {
            let a = de!(crate::chat::ScreenshotResponseArgs, args);
            crate::chat::screenshot_response_inner(state, a).await?;
            Value::Null
        }

        "pty_open" => {
            let a = de!(crate::pty::PtyOpenArgs, args);
            let summary = crate::pty::pty_open_inner(state, a).await?;
            serde_json::to_value(summary).unwrap_or(Value::Null)
        }

        "pty_write" => {
            let a = de!(crate::pty::PtyWriteArgs, args);
            state.pty.write_text(&a.session_id, a.data).await?;
            Value::Null
        }

        "pty_resize" => {
            let a = de!(crate::pty::PtyResizeArgs, args);
            crate::pty::pty_resize_inner(state, a).await?;
            Value::Null
        }

        "pty_close" => {
            let a = de!(crate::pty::PtyCloseArgs, args);
            crate::pty::pty_close_inner(state, a).await?;
            Value::Null
        }

        "pty_rename" => {
            let a = de!(crate::pty::PtyRenameArgs, args);
            crate::pty::pty_rename_inner(state, a).await?;
            Value::Null
        }

        "pty_replay" => {
            let a = de!(crate::pty::PtyReplayArgs, args);
            let replay = crate::pty::pty_replay_inner(state, a).await?;
            serde_json::to_value(replay).unwrap_or(Value::Null)
        }

        "fs_list" => {
            let a = de!(crate::files::FsListArgs, args);
            let entries = crate::files::fs_list_inner(a).await?;
            serde_json::to_value(entries).unwrap_or(json!([]))
        }

        "fs_read_text" => {
            let a = de!(crate::files::FsReadArgs, args);
            let text = crate::files::fs_read_text_inner(a).await?;
            serde_json::to_value(text).unwrap_or(Value::Null)
        }

        "fs_write_text" => {
            let a = de!(crate::files::FsWriteArgs, args);
            crate::files::fs_write_text_inner(a).await?;
            Value::Null
        }

        "fs_home" => {
            let home = crate::files::fs_home_inner();
            serde_json::to_value(home).unwrap_or(Value::Null)
        }

        "shell_run" => {
            let a = de!(crate::shell::RunShellCommandArgs, args);
            let result = crate::shell::run_shell_command(a).await?;
            serde_json::to_value(result).unwrap_or(Value::Null)
        }

        "notes_list" => {
            let summaries = crate::notes::notes_list_inner(state).await?;
            serde_json::to_value(summaries).unwrap_or(json!([]))
        }

        "notes_read" => {
            let a = de!(crate::notes::NoteIdArgs, args);
            let note = crate::notes::notes_read_inner(state, a).await?;
            serde_json::to_value(note).unwrap_or(Value::Null)
        }

        "notes_save" => {
            let a = de!(crate::notes::NoteSaveArgs, args);
            let note = crate::notes::notes_save_inner(state, a).await?;
            serde_json::to_value(note).unwrap_or(Value::Null)
        }

        "notes_delete" => {
            let a = de!(crate::notes::NoteIdArgs, args);
            crate::notes::notes_delete_inner(state, a).await?;
            Value::Null
        }

        "checkpoint_list" => {
            let items = crate::checkpoints::checkpoint_list_inner(state).await?;
            serde_json::to_value(items).unwrap_or(json!([]))
        }

        "checkpoint_read" => {
            let a = de!(crate::checkpoints::CheckpointIdArgs, args);
            let item = crate::checkpoints::checkpoint_read_inner(state, a).await?;
            serde_json::to_value(item).unwrap_or(Value::Null)
        }

        "checkpoint_save_from_session" => {
            let a = de!(crate::checkpoints::CheckpointSaveFromSessionArgs, args);
            let item = crate::checkpoints::checkpoint_save_from_session_inner(state, a).await?;
            serde_json::to_value(item).unwrap_or(Value::Null)
        }

        "checkpoint_delete" => {
            let a = de!(crate::checkpoints::CheckpointIdArgs, args);
            crate::checkpoints::checkpoint_delete_inner(state, a).await?;
            Value::Null
        }

        "workspace_startup" => {
            let ws = crate::workspace::workspace_startup_inner().await?;
            serde_json::to_value(ws).unwrap_or(Value::Null)
        }

        _ => return Err(format!("unknown command: {name}")),
    };
    Ok(result)
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    axum::Extension(tx): axum::Extension<broadcast::Sender<ServerEvent>>,
    AxState(state): AxState<Arc<AppState>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| ws_connection(socket, tx, state))
}

async fn ws_connection(mut socket: WebSocket, tx: broadcast::Sender<ServerEvent>, state: Arc<AppState>) {
    let mut rx = tx.subscribe();
    loop {
        tokio::select! {
            event = rx.recv() => {
                match event {
                    Ok(ev) => {
                        let json = serde_json::to_string(&ev).unwrap_or_default();
                        if socket.send(Message::Text(json.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(frame) = serde_json::from_str::<serde_json::Value>(text.as_str()) {
                            let op = frame.get("op").and_then(|v| v.as_str()).unwrap_or("");
                            match op {
                                "pty_write" => {
                                    let sid = frame["session_id"].as_str().unwrap_or("");
                                    let data = frame["data"].as_str().unwrap_or("");
                                    let _ = state.pty.write_text(sid, data.to_string()).await;
                                }
                                "pty_resize" => {
                                    let sid = frame["session_id"].as_str().unwrap_or("").to_string();
                                    let rows = frame["rows"].as_u64().unwrap_or(30) as u16;
                                    let cols = frame["cols"].as_u64().unwrap_or(100) as u16;
                                    let args = crate::pty::PtyResizeArgs { session_id: sid, rows, cols };
                                    let _ = crate::pty::pty_resize_inner(&state, args).await;
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spa_path_returns_dist_relative_to_cwd() {
        let p = spa_path();
        assert!(p.ends_with("dist"), "got: {}", p.display());
    }

    #[tokio::test]
    async fn ws_endpoint_upgrades() {
        // Spin up a real TCP listener so hyper can handle the HTTP/1.1 upgrade
        // handshake and axum's WebSocketUpgrade extractor returns 101.
        let (tx, _rx) = broadcast::channel::<ServerEvent>(16);
        let state = Arc::new(AppState::new());
        let app = router(state, tx);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        // Connect via raw TCP and send a minimal HTTP/1.1 WebSocket upgrade request.
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let request = format!(
            "GET /api/ws HTTP/1.1\r\n\
             Host: localhost\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\
             \r\n"
        );
        tokio::io::AsyncWriteExt::write_all(&mut stream, request.as_bytes())
            .await
            .unwrap();

        // Read the response status line.
        let mut buf = [0u8; 256];
        let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf).await.unwrap();
        let response = std::str::from_utf8(&buf[..n]).unwrap_or("");
        assert!(
            response.starts_with("HTTP/1.1 101"),
            "expected 101 Switching Protocols, got: {response:?}"
        );
    }
}
