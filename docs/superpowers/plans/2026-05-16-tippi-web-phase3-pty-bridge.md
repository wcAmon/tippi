# 子專案 B / Phase 3：PTY-over-WebSocket Bridge Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Steps use checkbox (`- [ ]`) syntax.

**Goal:** 讓瀏覽器端的終端機透過 WebSocket 即時傳送按鍵/resize,而非走 HTTP POST(延遲太高無法支撐 TUI)。同時確保 screenshot 往返已透過既有 Phase 2 基礎可運作。

**Architecture:** `ws_connection` 加收 `Arc<AppState>`,解析 client→server JSON 控制幀 `{op:"pty_write"|"pty_resize",...}` 直接呼叫 `state.pty.*`。前端 `transport.ts` 匯出 `wsSend(msg)`,`tauri.ts` 的 `pty.write`/`pty.resize` 在 web 模式走 WS 控制幀而非 POST。`pty_replay`(重連)和 `screenshot` 已經透過 Phase 2 的 REST+WS 事件管道可運作,無需額外工作。

**Tech Stack:** Rust (axum WS, `src-tauri/src/serve.rs`)；TypeScript (`src/api/transport.ts`, `src/api/tauri.ts`)。

---

### Task 1: Backend — WS 解析 PTY 控制幀

**Files:** Modify `src-tauri/src/serve.rs`

- [ ] **Step 1: 修改 ws_handler 傳 state** — `ws_handler` 加 `AxState(state): AxState<Arc<AppState>>` 參數,傳給 `ws_connection`:

```rust
async fn ws_handler(
    ws: WebSocketUpgrade,
    AxState(state): AxState<Arc<AppState>>,
    axum::Extension(tx): axum::Extension<broadcast::Sender<ServerEvent>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| ws_connection(socket, tx, state))
}
```

- [ ] **Step 2: ws_connection 加 state + 解析控制幀** — 簽名改為 `async fn ws_connection(mut socket: WebSocket, tx: broadcast::Sender<ServerEvent>, state: Arc<AppState>)`,把 `_ => {}` 替換為：

```rust
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(frame) = serde_json::from_str::<serde_json::Value>(&text) {
                            let op = frame.get("op").and_then(|v| v.as_str()).unwrap_or("");
                            match op {
                                "pty_write" => {
                                    let sid = frame["session_id"].as_str().unwrap_or("");
                                    let data = frame["data"].as_str().unwrap_or("");
                                    let _ = state.pty.write_text(sid, data.to_string()).await;
                                }
                                "pty_resize" => {
                                    let sid = frame["session_id"].as_str().unwrap_or("");
                                    let rows = frame["rows"].as_u64().unwrap_or(30) as u16;
                                    let cols = frame["cols"].as_u64().unwrap_or(100) as u16;
                                    let _ = state.pty.resize(sid, rows, cols).await;
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
```

- [ ] **Step 3: 驗證編譯** — `cargo build --lib && cargo test --lib` → 全 pass (≥36), no errors.

- [ ] **Step 4: Commit**
```bash
git add src-tauri/src/serve.rs
git commit -m "feat(serve): parse PTY write/resize control frames from WebSocket"
```

---

### Task 2: Frontend — WS 控制幀 + pty.write/resize 走 WS

**Files:** Modify `src/api/transport.ts`, `src/api/tauri.ts`

- [ ] **Step 1: transport.ts 加 wsSend** — 在 `export function convertFileSrc` 之前加：

```typescript
// ─── WS Control Frames (low-latency PTY input) ───────────────────────────

export function wsSend(msg: Record<string, unknown>): void {
  ensureWs();
  if (ws && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify(msg));
  }
}
```

- [ ] **Step 2: tauri.ts 的 pty.write/resize 走 WS** — 修改 `src/api/tauri.ts` 的 `pty` object:

```typescript
import { invoke, listen, convertFileSrc, wsSend } from "./transport";
```

然後把：
```typescript
  write: (session_id: string, data: string) =>
    invoke<void>("pty_write", { args: { session_id, data } }),
  resize: (session_id: string, rows: number, cols: number) =>
    invoke<void>("pty_resize", { args: { session_id, rows, cols } }),
```
改為：
```typescript
  write: (session_id: string, data: string) => {
    wsSend({ op: "pty_write", session_id, data });
    return Promise.resolve();
  },
  resize: (session_id: string, rows: number, cols: number) => {
    wsSend({ op: "pty_resize", session_id, rows, cols });
    return Promise.resolve();
  },
```

(在 Tauri 模式 `wsSend` 不會有 WS 連線,所以需判斷——不對,`ensureWs()` 在 Tauri 模式也會嘗試連。修正：`wsSend` 應在 Tauri 模式改走 invoke。更好的方案：保持 `pty.write/resize` 用 invoke（兩種模式都走 invoke → Tauri 走 IPC / web 走 POST），但在 web 模式改用 wsSend。)

更正：用條件分流：
```typescript
  write: (session_id: string, data: string) => {
    if ("__TAURI_INTERNALS__" in window) {
      return invoke<void>("pty_write", { args: { session_id, data } });
    }
    wsSend({ op: "pty_write", session_id, data });
    return Promise.resolve();
  },
  resize: (session_id: string, rows: number, cols: number) => {
    if ("__TAURI_INTERNALS__" in window) {
      return invoke<void>("pty_resize", { args: { session_id, rows, cols } });
    }
    wsSend({ op: "pty_resize", session_id, rows, cols });
    return Promise.resolve();
  },
```

- [ ] **Step 3: pnpm build** — `pnpm build` → tsc 無錯、vite build 成功。

- [ ] **Step 4: Commit**
```bash
git add src/api/transport.ts src/api/tauri.ts dist/
git commit -m "feat(transport): PTY write/resize via WebSocket in web mode"
```

---

### Task 3: 端到端驗證

- [ ] **Step 1: 程式化煙霧** — start headless server, connect WS, send a pty_write frame, confirm event comes back (pty-output). 使用者手動在瀏覽器確認終端機互動（含 vim/htop TUI）。

---

## 範圍確認

- `pty_replay`：已經透過 `POST /api/cmd/pty_replay` 可用(Phase 2)。前端 `pty.replay()` 用 `invoke` → web 走 POST，足夠(replay 不是 per-keystroke,一次性重畫)。✅
- `screenshot`：`screenshot-request` 事件走 WS 推到瀏覽器；瀏覽器回送走 `POST /api/cmd/screenshot_response`(Phase 2 已有)。✅
- PTY input/resize：本 Phase 3 的核心新增。✅
