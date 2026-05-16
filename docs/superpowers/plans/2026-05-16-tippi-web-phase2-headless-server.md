# 子專案 B / Phase 2：Headless Axum Server + 前端 Transport Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Steps use checkbox (`- [ ]`) syntax.

**Goal:** 建立 `tippi serve --port 1421` headless 模式——axum 服務 SPA + REST 命令 + WebSocket 事件推送 + 檔案端點；前端透過 transport 抽象層自動偵測環境走 Tauri IPC 或 HTTP+WS。瀏覽器 localhost 可 chat + 瀏覽檔案（PTY 輸入/resize 為 Phase 3）。

**Architecture:** `main.rs` 依 CLI arg 分流：無 arg → Tauri GUI（現狀）；`serve [--port]` → `serve_main()`（headless，不建 Tauri 視窗）。`serve_main` 組 `AppState`、注入 `WsSink`（broadcast-based `EventSink`）、boot（偵測 CLI / start MLX）、起 axum。axum Router：`GET /*` serve dist/ SPA、`POST /api/cmd/:name` 通用命令分派、`GET /api/ws` 訂閱 broadcast 推事件、`GET /api/file?path=` 服務本機檔案。前端 `transport.ts` 偵測 `window.__TAURI_INTERNALS__` 選 Tauri 或 HTTP+WS；既有 `api/tauri.ts` 對外介面不變（React 元件零改動）。

**Tech Stack:** Rust（axum 0.8、tower-http 0.6 ServeDir、tokio broadcast）；TypeScript（Vite、React）；無新前端 npm 依賴（fetch + WebSocket 為原生 API）。

**Spec:** `docs/superpowers/specs/2026-05-16-tippi-q3-model-and-web-version-design.md`（B2–B3 部分；B4 PTY bridge 為 Phase 3）

---

## File Structure

| 檔案 | 責任 | 變更 |
|---|---|---|
| `src-tauri/Cargo.toml` | 依賴 | 加 axum、tower-http、tower |
| `src-tauri/src/events.rs` | 事件出口 | 加 `WsSink`（broadcast）+ `ServerEvent` + 測試 |
| `src-tauri/src/serve.rs` | Headless HTTP/WS server | **新建**：axum Router + cmd dispatch + WS endpoint + file endpoint |
| `src-tauri/src/lib.rs` | 模組宣告 + 入口 | 加 `pub mod serve;`；匯出 `serve_main` |
| `src-tauri/src/main.rs` | CLI 分流 | 解析 `serve` 子命令 → `serve_main()` |
| `src/api/transport.ts` | 前端傳輸抽象 | **新建**：tauriTransport / webTransport + env 偵測 |
| `src/api/tauri.ts` | 前端 API 層 | 改用 transport（`invoke`/`listen` 不再直接 import Tauri） |
| `vite.config.ts` | 開發設定 | 加 proxy `/api` → `localhost:1421` |

---

### Task 1: Cargo 依賴 + WsSink

**Files:**
- Modify: `src-tauri/Cargo.toml`
- Modify: `src-tauri/src/events.rs`

- [ ] **Step 1: 加依賴** — 在 `src-tauri/Cargo.toml` 的 `[dependencies]` 區塊（`base64 = "0.22"` 之後）新增：

```toml
# Web server (headless mode)
axum = { version = "0.8", features = ["ws"] }
tower-http = { version = "0.6", features = ["fs", "cors"] }
tower = "0.5"
```

- [ ] **Step 2: 寫失敗測試** — 在 `src-tauri/src/events.rs` 的 `#[cfg(test)] mod tests` 內新增：

```rust
    #[tokio::test]
    async fn ws_sink_broadcasts_events_to_subscriber() {
        let (tx, _) = tokio::sync::broadcast::channel::<ServerEvent>(64);
        let sink = WsSink(tx.clone());
        let mut rx = tx.subscribe();
        emit(&sink, "test-event", serde_json::json!({"x": 1}));
        let got = rx.recv().await.unwrap();
        assert_eq!(got.event, "test-event");
        assert_eq!(got.payload, serde_json::json!({"x": 1}));
    }
```

- [ ] **Step 3: 跑測試確認 fail** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib events:: -- --nocapture`。Expected：編譯失敗（`WsSink`/`ServerEvent` 未定義）。

- [ ] **Step 4: 實作** — 在 `src-tauri/src/events.rs` 的 `pub struct NoopSink;` 之後、`#[cfg(test)]` 之前，新增：

```rust
/// An event pushed from server to all connected WebSocket clients.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ServerEvent {
    pub event: String,
    pub payload: serde_json::Value,
}

/// Headless-mode sink: broadcasts events to all WebSocket subscribers.
pub struct WsSink(pub tokio::sync::broadcast::Sender<ServerEvent>);

impl EventSink for WsSink {
    fn emit_value(&self, event: &str, payload: serde_json::Value) {
        let _ = self.0.send(ServerEvent {
            event: event.to_string(),
            payload,
        });
    }
}
```

同時在 `#[cfg(test)] mod tests` 的 imports 區加上 `use tokio;`（若尚無）。確認 test module 有 `use super::*;` 已經涵蓋 `WsSink`/`ServerEvent`/`emit`。

- [ ] **Step 5: 跑測試確認 pass** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib events:: -- --nocapture`。Expected：2 passed（原有 + 新 ws_sink test）。`cargo build --lib` 成功。

- [ ] **Step 6: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/src/events.rs
git commit -m "feat(events): WsSink broadcast implementation + axum/tower deps"
```

---

### Task 2: serve.rs 骨架（Router + SPA + /api/file）

**Files:**
- Create: `src-tauri/src/serve.rs`
- Modify: `src-tauri/src/lib.rs`（加 `pub mod serve;`）

- [ ] **Step 1: 建立 serve.rs 骨架並測試 SPA fallback** — 建立 `src-tauri/src/serve.rs`：

```rust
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
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("tippi=info")),
        )
        .init();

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
        .route("/api/file", get(file_handler))
        .with_state(state.clone())
        .fallback_service(ServeDir::new(&spa_dir).append_index_html_on_directories(true))
}

/// Resolve the path to the built SPA (`dist/`).
fn spa_path() -> PathBuf {
    // In dev: relative to cwd (project root has dist/ after `pnpm build`).
    // In release: relative to the binary.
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
    from_cwd // fallback
}

#[derive(Deserialize)]
struct FileQuery {
    path: String,
}

async fn file_handler(Query(q): Query<FileQuery>) -> impl IntoResponse {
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
        // In test CWD is src-tauri/; dist is ../dist (built by pnpm build).
        let p = spa_path();
        // The path must end in "dist" (may or may not exist in CI, but the
        // function returns a PathBuf either way; we just check the structure).
        assert!(p.ends_with("dist"), "got: {}", p.display());
    }
}
```

注意：需在 `Cargo.toml` 加 `mime_guess = "2"`（小工具 crate，用於 `/api/file` 的 Content-Type）：

```toml
mime_guess = "2"
```

- [ ] **Step 2: lib.rs 加 mod** — 在 `src-tauri/src/lib.rs` 的模組宣告區加：

```rust
pub mod serve;
```
（pub 讓 main.rs 可呼叫 `serve_main`。放在 `mod search;` 之後。）

- [ ] **Step 3: 跑測試確認 pass** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib serve:: -- --nocapture`。Expected：PASS（`spa_path_returns_dist_relative_to_cwd`）。`cargo build --lib` 成功。

- [ ] **Step 4: Commit**

```bash
git add src-tauri/Cargo.toml src-tauri/src/serve.rs src-tauri/src/lib.rs
git commit -m "feat(serve): axum router scaffold with SPA serve + /api/file"
```

---

### Task 3: /api/cmd 通用命令分派

**Files:**
- Modify: `src-tauri/src/serve.rs`（加 `cmd_handler` + 命令對應邏輯）
- Modify: `src-tauri/src/chat.rs`（提取 `chat_send_inner`）
- Modify: `src-tauri/src/pty.rs`（提取 `pty_open_inner`）

- [ ] **Step 1: 提取 chat_send_inner** — 在 `src-tauri/src/chat.rs` 中，將現有 `pub async fn chat_send(state: State<'_, Arc<AppState>>, args: ChatSendArgs) -> Result<ChatTurn, String>` 重構為：

```rust
#[tauri::command]
pub async fn chat_send(
    state: State<'_, Arc<AppState>>,
    args: ChatSendArgs,
) -> Result<ChatTurn, String> {
    chat_send_inner(&state, args).await
}

pub async fn chat_send_inner(
    state: &Arc<AppState>,
    args: ChatSendArgs,
) -> Result<ChatTurn, String> {
    // ... 原 chat_send body 全搬到這裡（只改第一行從 State 的 deref 變成直接用 &Arc）
}
```

`chat_send_inner` 的 body 就是現有 `chat_send` 的完整 body（從 `let MlxStatus::Ready ...` 開始到函式結尾的所有程式碼），不做任何邏輯修改。唯一差異：`state` 的類型從 `State<'_, Arc<AppState>>` 變成 `&Arc<AppState>`；由於 `State` 的 `Deref` 就是 `&Arc<AppState>`，所有 `state.xxx` 存取完全相同。

- [ ] **Step 2: 提取 pty_open_inner** — 同樣模式，在 `src-tauri/src/pty.rs`：

```rust
#[tauri::command]
pub async fn pty_open(
    state: State<'_, Arc<AppState>>,
    args: PtyOpenArgs,
) -> Result<SessionSummary, String> {
    pty_open_inner(&state, args).await
}

pub async fn pty_open_inner(
    state: &Arc<AppState>,
    args: PtyOpenArgs,
) -> Result<SessionSummary, String> {
    // ... 原 pty_open body 搬到這裡
}
```

- [ ] **Step 3: 驗證回歸** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib -- --nocapture` → 全 PASS（33）。提取不改邏輯。

- [ ] **Step 4: 加 cmd_handler 到 serve.rs** — 在 `src-tauri/src/serve.rs` 加入命令分派路由與 handler。修改 `router()` 加入 `/api/cmd/:name` 路由：

```rust
use axum::extract::Path;
use axum::Json;
use serde_json::Value;

pub fn router(state: Arc<AppState>, tx: broadcast::Sender<ServerEvent>) -> Router {
    let spa_dir = spa_path();

    Router::new()
        .route("/api/cmd/{name}", axum::routing::post(cmd_handler))
        .route("/api/file", get(file_handler))
        .with_state(state.clone())
        .fallback_service(ServeDir::new(&spa_dir).append_index_html_on_directories(true))
}

async fn cmd_handler(
    Path(name): Path<String>,
    AxState(state): AxState<Arc<AppState>>,
    body: axum::body::Bytes,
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
    use crate::{chat, checkpoints, config, files, notes, pty, shell, workspace};

    macro_rules! de {
        ($t:ty, $v:expr) => {
            serde_json::from_value::<$t>($v.clone()).map_err(|e| format!("bad args: {e}"))?
        };
    }

    let result: Value = match name {
        // Chat
        "chat_send" => {
            let a = de!(chat::ChatSendArgs, args);
            let r = chat::chat_send_inner(state, a).await?;
            serde_json::to_value(r).unwrap_or_default()
        }
        "chat_history" => {
            let r = state.chat.turns.read().await.clone();
            serde_json::to_value(r).unwrap_or_default()
        }
        "chat_clear" => {
            state.chat.turns.write().await.clear();
            Value::Null
        }
        "mlx_status" => {
            let r = state.mlx.status().await;
            serde_json::to_value(r).unwrap_or_default()
        }
        "capabilities_get" => {
            let r = state.capabilities.read().await.clone();
            serde_json::to_value(r).unwrap_or_default()
        }
        "capabilities_refresh" => {
            let caps = crate::delegate::detect_all().await;
            *state.capabilities.write().await = caps.clone();
            serde_json::to_value(caps).unwrap_or_default()
        }
        "screenshot_response" => {
            let a = de!(chat::ScreenshotResponseArgs, args);
            chat::screenshot_response_inner(state, a).await?;
            Value::Null
        }
        // PTY
        "pty_list" => {
            let r = state.pty.list().await;
            serde_json::to_value(r).unwrap_or_default()
        }
        "pty_open" => {
            let a = de!(pty::PtyOpenArgs, args);
            let r = pty::pty_open_inner(state, a).await?;
            serde_json::to_value(r).unwrap_or_default()
        }
        "pty_write" => {
            let a = de!(pty::PtyWriteArgs, args);
            state.pty.write_bytes(&a.session_id, a.data.as_bytes()).await
                .map_err(|e| e.to_string())?;
            Value::Null
        }
        "pty_resize" => {
            let a = de!(pty::PtyResizeArgs, args);
            state.pty.resize(&a.session_id, a.rows, a.cols).await
                .map_err(|e| e.to_string())?;
            Value::Null
        }
        "pty_close" => {
            let a = de!(pty::PtyCloseArgs, args);
            state.pty.close(&a.session_id).await
                .map_err(|e| e.to_string())?;
            Value::Null
        }
        "pty_rename" => {
            let a = de!(pty::PtyRenameArgs, args);
            state.pty.rename(&a.session_id, &a.title).await
                .map_err(|e| e.to_string())?;
            Value::Null
        }
        "pty_replay" => {
            let a = de!(pty::PtyReplayArgs, args);
            let r = state.pty.replay(&a.session_id).await
                .ok_or_else(|| format!("no session {}", a.session_id))?;
            serde_json::to_value(r).unwrap_or_default()
        }
        // Files
        "fs_list" => {
            let a = de!(files::FsListArgs, args);
            let r = files::fs_list_inner(&a)?;
            serde_json::to_value(r).unwrap_or_default()
        }
        "fs_read_text" => {
            let a = de!(files::FsReadTextArgs, args);
            let r = files::fs_read_text_inner(&a)?;
            serde_json::to_value(r).unwrap_or_default()
        }
        "fs_write_text" => {
            let a = de!(files::FsWriteTextArgs, args);
            files::fs_write_text_inner(&a)?;
            Value::Null
        }
        "fs_home" => {
            let r = files::fs_home_inner()?;
            serde_json::to_value(r).unwrap_or_default()
        }
        // Shell
        "shell_run" => {
            let a = de!(shell::RunShellCommandArgs, args);
            let r = shell::run_shell_command(a).await?;
            serde_json::to_value(r).unwrap_or_default()
        }
        // Notes
        "notes_list" => {
            let r = notes::list_notes_inner(&state.notes_dir)?;
            serde_json::to_value(r).unwrap_or_default()
        }
        "notes_read" => {
            let a = de!(notes::NotesReadArgs, args);
            let r = notes::read_note_inner(&state.notes_dir, &a.id)?;
            serde_json::to_value(r).unwrap_or_default()
        }
        "notes_save" => {
            let a = de!(notes::NoteSaveArgs, args);
            let r = notes::save_note_inner(&state.notes_dir, a)?;
            serde_json::to_value(r).unwrap_or_default()
        }
        "notes_delete" => {
            let a = de!(notes::NotesDeleteArgs, args);
            notes::delete_note_inner(&state.notes_dir, &a.id)?;
            Value::Null
        }
        // Checkpoints
        "checkpoint_list" => {
            let r = checkpoints::list_inner(&state.checkpoints_dir)?;
            serde_json::to_value(r).unwrap_or_default()
        }
        "checkpoint_read" => {
            let a = de!(checkpoints::CheckpointReadArgs, args);
            let r = checkpoints::read_inner(&state.checkpoints_dir, &a.id)?;
            serde_json::to_value(r).unwrap_or_default()
        }
        "checkpoint_save_from_session" => {
            let a = de!(checkpoints::CheckpointSaveArgs, args);
            let r = checkpoints::save_from_session_inner(state, a).await?;
            serde_json::to_value(r).unwrap_or_default()
        }
        "checkpoint_delete" => {
            let a = de!(checkpoints::CheckpointDeleteArgs, args);
            checkpoints::delete_inner(&state.checkpoints_dir, &a.id)?;
            Value::Null
        }
        // Config
        "config_get" => {
            let r = state.config.read().await.clone();
            serde_json::to_value(r).unwrap_or_default()
        }
        "config_set" => {
            let cfg = serde_json::from_value::<crate::config::Config>(
                payload.get("config").cloned().unwrap_or(Value::Null),
            ).map_err(|e| format!("bad config: {e}"))?;
            let data_dir = state.data_dir.clone();
            let mut current = state.config.write().await;
            *current = cfg.clone();
            drop(current);
            tokio::task::spawn_blocking(move || cfg.save(&data_dir))
                .await.map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Value::Null
        }
        // Workspace
        "workspace_startup" => {
            let r = workspace::workspace_startup_inner();
            serde_json::to_value(r).unwrap_or_default()
        }
        _ => return Err(format!("unknown command: {name}")),
    };
    Ok(result)
}
```

**注意：** 上述 dispatch 引用了尚未存在的 `_inner` 函式（`files::fs_list_inner`、`notes::list_notes_inner`、`checkpoints::list_inner` 等）。它們是簡單的 logic 提取——把 Tauri command 的 body 搬到一個 plain fn（接 `&Path` 或直接參數，不接 `State<>`）。各模組需逐一提取。由於這些函式 body 都是 1-5 行的直接 state/filesystem 操作，subagent 應依編譯器錯誤逐模組提取（每個 `xxx_inner` 是對應 Tauri command body 的直接搬移，只把 `State<'_, Arc<AppState>>` 換成 `&Arc<AppState>` 或 `&Path`）。

同時各模組的 Args struct 須加 `pub` 並確保 `Deserialize`（既有的 `#[derive(Deserialize)]` 已在大多數上）。

- [ ] **Step 5: 逐模組提取 inner 函式直到編譯通過** — 對每個編譯器指出的缺失 `xxx_inner`，在對應模組內：
  1. 將 Tauri command body 移到 `pub async fn xxx_inner(...)` 
  2. Tauri command 變成呼叫 inner 的 one-liner
  3. 確保 Args structs 為 `pub`

這是機械性的、由編譯器驅動的逐個提取。具體策略：跑 `cargo build --lib`，看第一個 unresolved `xxx_inner`，提取它，重新 build，重複直到全 pass。

- [ ] **Step 6: 全回歸** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib -- --nocapture` → 全 PASS（count ≥ 33）。`cargo build --lib` 成功。

- [ ] **Step 7: Commit**

```bash
git add src-tauri/src/
git commit -m "feat(serve): /api/cmd generic command dispatch with inner-fn extraction"
```

---

### Task 4: WebSocket 事件端點

**Files:**
- Modify: `src-tauri/src/serve.rs`（加 WS route + handler）

- [ ] **Step 1: 寫失敗測試** — 在 `src-tauri/src/serve.rs` 的 `#[cfg(test)] mod tests` 內新增：

```rust
    #[tokio::test]
    async fn ws_endpoint_is_routable() {
        // Just verify the route exists and upgrades are handled (full WS
        // integration requires a real client; tested in e2e Step 9).
        let (tx, _) = tokio::sync::broadcast::channel::<ServerEvent>(16);
        let state = Arc::new(AppState::new());
        let app = router(state, tx);
        let req = axum::http::Request::builder()
            .uri("/api/ws")
            .header("upgrade", "websocket")
            .header("connection", "Upgrade")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .header("sec-websocket-version", "13")
            .body(axum::body::Body::empty())
            .unwrap();
        let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
        assert_eq!(resp.status(), axum::http::StatusCode::SWITCHING_PROTOCOLS);
    }
```

- [ ] **Step 2: 跑測試確認 fail** — compile fail（`/api/ws` 路由不存在 → 返回 404/fallback，非 101）。

- [ ] **Step 3: 實作** — 在 `serve.rs` 的 `router()` 內 `.route("/api/cmd/{name}", ...)` 之後加 WS 路由，並新增 handler：

在 router 加入（需把 `tx` 存入 state 或作為 Extension）：

```rust
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};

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

async fn ws_handler(
    ws: WebSocketUpgrade,
    axum::Extension(tx): axum::Extension<broadcast::Sender<ServerEvent>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| ws_connection(socket, tx))
}

async fn ws_connection(mut socket: WebSocket, tx: broadcast::Sender<ServerEvent>) {
    let mut rx = tx.subscribe();
    loop {
        tokio::select! {
            event = rx.recv() => {
                match event {
                    Ok(ev) => {
                        let json = serde_json::to_string(&ev).unwrap_or_default();
                        if socket.send(Message::Text(json)).await.is_err() {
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
                    Some(Ok(Message::Text(_text))) => {
                        // Phase 3: parse PTY input/resize control frames here.
                        // For now, ignore client→server text messages.
                    }
                    _ => {}
                }
            }
        }
    }
}
```

- [ ] **Step 4: 跑測試確認 pass** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib serve:: -- --nocapture` → pass。全 lib 測試 pass。

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/serve.rs
git commit -m "feat(serve): WebSocket endpoint subscribes to event broadcast"
```

---

### Task 5: CLI 分流（main.rs → `tippi serve`）

**Files:**
- Modify: `src-tauri/src/main.rs`

- [ ] **Step 1: 實作** — 將 `src-tauri/src/main.rs` 改為：

```rust
// Tippi — terminal + file + AI desktop companion.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.get(1).map(|s| s.as_str()) == Some("serve") {
        let port = args
            .iter()
            .position(|a| a == "--port")
            .and_then(|i| args.get(i + 1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(1421);
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(tippi_lib::serve::serve_main(port));
    } else {
        tippi_lib::run();
    }
}
```

- [ ] **Step 2: build** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo build 2>&1 | tail -3` → full binary Finished。全 lib 測試仍 pass。

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/main.rs
git commit -m "feat(cli): tippi serve [--port N] headless mode entry"
```

---

### Task 6: 前端 transport 抽象

**Files:**
- Create: `src/api/transport.ts`
- Modify: `src/api/tauri.ts`
- Modify: `vite.config.ts`（dev proxy）

- [ ] **Step 1: 建立 transport.ts** — 建立 `src/api/transport.ts`：

```typescript
// Transport abstraction: route invoke/listen to Tauri IPC or HTTP+WebSocket
// depending on runtime environment. React components use api/tauri.ts which
// calls these — zero component changes needed.

type UnlistenFn = () => void;
type Listener<T> = (payload: T) => void;

const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

// ─── Invoke (command calls) ───────────────────────────────────────────────

async function webInvoke<T>(cmd: string, payload?: Record<string, unknown>): Promise<T> {
  const resp = await fetch(`/api/cmd/${cmd}`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: payload ? JSON.stringify(payload) : undefined,
  });
  if (!resp.ok) {
    const text = await resp.text();
    throw new Error(text || `${cmd} failed (${resp.status})`);
  }
  const text = await resp.text();
  if (!text) return null as unknown as T;
  return JSON.parse(text) as T;
}

let tauriInvoke: typeof webInvoke | null = null;

export async function invoke<T>(cmd: string, payload?: Record<string, unknown>): Promise<T> {
  if (isTauri) {
    if (!tauriInvoke) {
      const mod = await import("@tauri-apps/api/core");
      tauriInvoke = mod.invoke as typeof webInvoke;
    }
    return tauriInvoke<T>(cmd, payload);
  }
  return webInvoke<T>(cmd, payload);
}

// ─── Listen (server→client events) ───────────────────────────────────────

interface ServerEvent {
  event: string;
  payload: unknown;
}

let ws: WebSocket | null = null;
const listeners = new Map<string, Set<Listener<unknown>>>();

function ensureWs() {
  if (ws && ws.readyState <= WebSocket.OPEN) return;
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  ws = new WebSocket(`${proto}//${location.host}/api/ws`);
  ws.onmessage = (ev) => {
    try {
      const msg: ServerEvent = JSON.parse(ev.data);
      const set = listeners.get(msg.event);
      if (set) set.forEach((fn) => fn(msg.payload));
    } catch { /* ignore non-JSON */ }
  };
  ws.onclose = () => {
    // Auto-reconnect after 2s
    setTimeout(ensureWs, 2000);
  };
}

function webListen<T>(event: string, fn: Listener<T>): UnlistenFn {
  ensureWs();
  if (!listeners.has(event)) listeners.set(event, new Set());
  const set = listeners.get(event)!;
  set.add(fn as Listener<unknown>);
  return () => { set.delete(fn as Listener<unknown>); };
}

let tauriListen: ((event: string, fn: Listener<unknown>) => Promise<UnlistenFn>) | null = null;

export async function listen<T>(event: string, fn: Listener<T>): Promise<UnlistenFn> {
  if (isTauri) {
    if (!tauriListen) {
      const mod = await import("@tauri-apps/api/event");
      tauriListen = (evt, cb) => mod.listen(evt, (e) => cb(e.payload));
    }
    return tauriListen(event, fn as Listener<unknown>);
  }
  return webListen(event, fn);
}
```

- [ ] **Step 2: 修改 api/tauri.ts** — 將 `src/api/tauri.ts` 的頂部 imports：

```typescript
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
```

改為：

```typescript
import { invoke, listen } from "./transport";

type UnlistenFn = () => void;

function convertFileSrc(path: string): string {
  if ("__TAURI_INTERNALS__" in window) {
    // Dynamic import to avoid bundling @tauri-apps/api in web builds
    // For the sync convertFileSrc we use the URL pattern directly
    return `asset://localhost/${encodeURIComponent(path)}`;
  }
  return `/api/file?path=${encodeURIComponent(path)}`;
}
```

同時移除已不需要的 `export { convertFileSrc };`（改為在上方定義後 export）：在檔案頂部改為 `export { convertFileSrc };`（保留原有的 re-export 行為）。

- [ ] **Step 3: Vite dev proxy** — 在 `vite.config.ts` 的 `server:` 物件加 proxy（讓 dev 的 localhost:1420 把 /api/* 轉給 headless server localhost:1421）：

```typescript
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? { protocol: "ws", host, port: 1421 }
      : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
    proxy: {
      "/api": {
        target: "http://127.0.0.1:1421",
        changeOrigin: true,
        ws: true,
      },
    },
  },
});
```

- [ ] **Step 4: 前端 build 驗證** — `cd /Users/wake/Desktop/tippi && pnpm build` → 成功（tsc + vite build；確認 TypeScript 編譯無錯誤，transport.ts 被打包）。更新 dist/。

- [ ] **Step 5: Commit**

```bash
git add src/api/transport.ts src/api/tauri.ts vite.config.ts dist/
git commit -m "feat(transport): frontend detects Tauri/web and routes invoke/listen"
```

---

### Task 7: 端到端煙霧驗證

**Files:** 無 code 改動（純驗證 + 調修）

- [ ] **Step 1: headless server 啟動驗證** — 先確保 `dist/` 已由 `pnpm build` 產出。然後：

```bash
cd /Users/wake/Desktop/tippi/src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo build && ../target/debug/tippi serve --port 1421 &
sleep 5
curl -s http://127.0.0.1:1421/ | head -5   # SPA index.html
curl -s http://127.0.0.1:1421/api/cmd/config_get -X POST | head -c 200  # config JSON
curl -s http://127.0.0.1:1421/api/cmd/fs_home -X POST   # home path
kill %1
```

- [ ] **Step 2: WS 事件驗證（可選，curl websocket 或 websocat）** — 使用 `websocat`（若有）或手動 browser DevTools console：開啟 `ws://127.0.0.1:1421/api/ws`，觸發一個 chat（POST /api/cmd/chat_send），確認 WS 接收到 `chat-turn`/`chat-delta` 事件。

- [ ] **Step 3: 瀏覽器驗證** — 瀏覽器開 `http://127.0.0.1:1421`：
  - SPA 載入（React 渲染正常）
  - 檔案瀏覽器顯示目錄（fs_list/fs_read_text 透過 /api/cmd）
  - ⌘K（或等效操作）送一條聊天 → 回覆串流到 UI（chat_send + WS chat-delta）
  - 狀態列顯示模型名稱（mlx_status + WS mlx-status）

**此步為手動 GUI 驗證，subagent 無法執行。** Subagent 可做 Step 1（programmatic）；Step 2-3 需使用者親驗。若 Step 1 的 curl 不通，subagent 應 debug + fix。

- [ ] **Step 4: 視需要修正** — 根據 curl/瀏覽器結果修正 serve.rs / transport.ts。這是典型的「逐 bug 修正直到 e2e 通」模式，非計畫性的——依實際錯誤判斷。

- [ ] **Step 5: 最終 Commit**（若有修正）

```bash
git add -A
git commit -m "fix(serve): end-to-end smoke fixes for Phase 2"
```

---

## Self-Review

**Spec 覆蓋（對照 spec B2–B3）**
- `GET /*` serve SPA → Task 2 ✅
- `POST /api/cmd/:name` 通用命令分派 → Task 3 ✅
- `GET /api/ws` WS 推事件 → Task 4 ✅
- `GET /api/file?path=` → Task 2 ✅
- WsSink(broadcast) → Task 1 ✅
- CLI `tippi serve [--port]` → Task 5 ✅
- 前端 transport 抽象（偵測 __TAURI_INTERNALS__、invoke→POST、listen→WS）→ Task 6 ✅
- Vite dev proxy → Task 6 Step 3 ✅
- axum 只綁 127.0.0.1 → Task 2 `serve_main` ✅
- 瀏覽器 localhost 驗證 chat + 檔案 → Task 7 ✅

**Placeholder scan**：Task 3 Step 4-5 的 inner-fn 提取是「由編譯器驅動、逐個提取」——不是 placeholder，是明確的策略（subagent 跑 build、讀第一個錯誤、提取對應 fn、重複）。每個 inner fn 的 body 就是原 Tauri command body 的搬移。dispatch 表已寫出全部 30+ 匹配臂的完整程式碼。✅

**Type consistency**：`ServerEvent { event: String, payload: Value }` 在 events.rs 與 transport.ts `{ event: string, payload: unknown }` 對應一致。`dispatch` 的 args 解構 `payload.get("args")` 對應前端 `invoke(name, { args: {...} })`。`config_set` 特殊讀 `payload.get("config")` 對應前端 `invoke("config_set", { config })` (見 api/tauri.ts:220 `settings.set: (config) => invoke("config_set", { config })`)。✅

**註記**：
- PTY 輸入/resize（client→server WS 控制幀）在 `ws_connection` 中明確 `// Phase 3` 佔位——不是 logic placeholder 而是 scope boundary。Phase 3 才接這條路。
- inner-fn 提取不改任何邏輯，只是 Tauri State 剝離；回歸由既有測試保證。
- Task 3 是最大任務（30+ 命令），可能需拆成多個 subagent iteration（逐模組 build-fix 循環）；subagent prompt 應允許多次 build-fix 迴圈而非一次全過。
