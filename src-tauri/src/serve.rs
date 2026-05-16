use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Query, State as AxState};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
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

pub fn router(state: Arc<AppState>, _tx: broadcast::Sender<ServerEvent>) -> Router {
    let spa_dir = spa_path();

    Router::new()
        .route("/api/file", get(file_handler))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spa_path_returns_dist_relative_to_cwd() {
        let p = spa_path();
        assert!(p.ends_with("dist"), "got: {}", p.display());
    }
}
