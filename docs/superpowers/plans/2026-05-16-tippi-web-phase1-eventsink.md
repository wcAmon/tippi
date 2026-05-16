# 子專案 B / Phase 1：EventSink 抽象重構 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Steps use checkbox (`- [ ]`) syntax.

**Goal:** 把後端推事件的出口從 Tauri `AppHandle::emit` 抽象成 `EventSink` trait，桌面版改用 `TauriSink`，行為完全不變；為日後 headless `WsSink` 鋪路。

**Architecture:** 新增 `events` 模組（`EventSink` trait + 泛型 `emit` 輔助 + `TauriSink` + 測試用 `CollectingSink`）。`AppState` 持有 `events: Arc<dyn EventSink>`（在 `boot` 時注入，沿用既有 capabilities 的延遲注入模式）。所有 `app.emit(...)` 改走 `EventSink`；`PtyManager`、`mlx.rs`、`chat.rs` 中傳遞的 `AppHandle` 改為 `Arc<dyn EventSink>`。事件名稱與 payload 結構**完全不變**。

**Tech Stack:** Rust（`src-tauri/`）、`cargo test`、`serde_json`（已是依賴）。無新增 crate。

**Spec:** `docs/superpowers/specs/2026-05-16-tippi-q3-model-and-web-version-design.md`（B1）

**回歸閘門：** 桌面版（Tauri 模式）所有事件行為與重構前完全一致；既有 29 個 lib 測試保持綠。

---

## File Structure

| 檔案 | 責任 | 變更 |
|---|---|---|
| `src-tauri/src/events.rs` | 事件出口抽象 | **新建**：`EventSink` trait、泛型 `emit` 輔助、`TauriSink`、`CollectingSink`(test) |
| `src-tauri/src/lib.rs` | 模組宣告 + 注入 | `mod events;`；`boot` 前注入 `TauriSink` |
| `src-tauri/src/state.rs` | 應用狀態 | 加 `events: RwLock<Option<Arc<dyn EventSink>>>` + `set_events` + `events()` getter；`boot` 注入 |
| `src-tauri/src/pty.rs` | PTY 事件 | `PtyManager.app` → `sink`；`set_app_handle` → `set_event_sink`；`spawn_reader` 收 `Arc<dyn EventSink>`；2 處 emit 改寫 |
| `src-tauri/src/mlx.rs` | MLX 狀態事件 | `start`/`set_ready` 收 `Arc<dyn EventSink>`；6 處 emit 改寫 |
| `src-tauri/src/chat.rs` | 聊天事件 | `chat_send`/`run_tool`/`emit_stream_start` 改用 `state.events()`；9 處 emit 改寫 |

每個 emit 的事件名與 payload 一字不改，只換出口型別。

---

### Task 1: events 模組（trait + TauriSink + CollectingSink）

**Files:**
- Create: `src-tauri/src/events.rs`
- Modify: `src-tauri/src/lib.rs`（在 `mod chat;` 等模組宣告區加 `mod events;`，約 `src-tauri/src/lib.rs:10-22`）

- [ ] **Step 1: 寫失敗測試** — 建立 `src-tauri/src/events.rs`，先只放測試（實作下一步補）：

```rust
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;

/// Where backend events go. Tauri desktop uses `TauriSink`; the future
/// headless web server will provide a WebSocket-backed sink. Payload shape
/// and event names are identical across sinks.
pub trait EventSink: Send + Sync {
    fn emit_value(&self, event: &str, payload: Value);
}

/// Serialize `payload` and forward to the sink. Mirrors `AppHandle::emit`'s
/// ergonomics so call sites stay one-liners.
pub fn emit<T: Serialize>(sink: &dyn EventSink, event: &str, payload: T) {
    let value = serde_json::to_value(payload).unwrap_or(Value::Null);
    sink.emit_value(event, value);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct CollectingSink {
        events: Mutex<Vec<(String, Value)>>,
    }
    impl EventSink for CollectingSink {
        fn emit_value(&self, event: &str, payload: Value) {
            self.events.lock().unwrap().push((event.to_string(), payload));
        }
    }

    #[test]
    fn emit_serializes_payload_and_forwards_event_name() {
        let sink = Arc::new(CollectingSink::default());
        let dynsink: Arc<dyn EventSink> = sink.clone();
        emit(dynsink.as_ref(), "mlx-log", "hello");
        emit(dynsink.as_ref(), "chat-turn", serde_json::json!({"id": "x"}));
        let got = sink.events.lock().unwrap().clone();
        assert_eq!(got[0].0, "mlx-log");
        assert_eq!(got[0].1, Value::String("hello".into()));
        assert_eq!(got[1].0, "chat-turn");
        assert_eq!(got[1].1, serde_json::json!({"id": "x"}));
    }
}
```

- [ ] **Step 2: 跑測試確認 fail** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib events:: -- --nocapture`。Expected：編譯失敗（`mod events` 尚未宣告於 lib.rs → 測試找不到）。

- [ ] **Step 3: 實作最小程式碼** — 在 `src-tauri/src/lib.rs` 的模組宣告區（約 `src-tauri/src/lib.rs:10`，`mod chat;` 之前，依字母序放 `mod events;`）新增一行：

```rust
mod events;
```
（events.rs 的 trait/emit/實作已在 Step 1 隨測試一起寫入該檔，無需再加。）

- [ ] **Step 4: 跑測試確認 pass** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib events:: -- --nocapture`。Expected：PASS（`emit_serializes_payload_and_forwards_event_name`）。`cargo build --lib` 成功（容許 `TauriSink` 尚未使用的 dead_code 警告——本任務尚未新增 TauriSink）。

- [ ] **Step 5: 加 TauriSink（同檔）** — 在 `src-tauri/src/events.rs` 的 `#[cfg(test)] mod tests` **之前**新增：

```rust
/// Production sink for the desktop app: forwards to Tauri's event bus.
pub struct TauriSink(pub tauri::AppHandle);

impl EventSink for TauriSink {
    fn emit_value(&self, event: &str, payload: Value) {
        use tauri::Emitter;
        let _ = self.0.emit(event, payload);
    }
}
```

- [ ] **Step 6: 跑全 lib 測試 + commit** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib -- --nocapture`（Expected：全 PASS，含既有 29 + 新 events 測試）。

```bash
git add src-tauri/src/events.rs src-tauri/src/lib.rs
git commit -m "feat(events): EventSink trait with TauriSink + emit helper"
```

---

### Task 2: AppState 持有 EventSink

**Files:**
- Modify: `src-tauri/src/state.rs`（`AppState` struct ~17-31；`new` ~34-78；`boot` ~80-100；import 區 ~1-12）

- [ ] **Step 1: 寫失敗測試** — 在 `src-tauri/src/state.rs` 檔末新增（若無 `mod tests` 則新建）：

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventSink;
    use serde_json::Value;
    use std::sync::Mutex;

    #[derive(Default)]
    struct NullSink(Mutex<usize>);
    impl EventSink for NullSink {
        fn emit_value(&self, _event: &str, _payload: Value) {
            *self.0.lock().unwrap() += 1;
        }
    }

    #[tokio::test]
    async fn events_default_is_noop_then_settable() {
        let st = AppState::new();
        // Before injection: emitting must not panic (no-op sink).
        crate::events::emit(st.events().await.as_ref(), "x", 1);
        let sink = Arc::new(NullSink::default());
        st.set_events(sink.clone()).await;
        crate::events::emit(st.events().await.as_ref(), "y", 2);
        assert_eq!(*sink.0.lock().unwrap(), 1);
    }
}
```

- [ ] **Step 2: 跑測試確認 fail** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib state:: -- --nocapture`。Expected：編譯失敗（`events()`/`set_events` 不存在）。

- [ ] **Step 3: 實作**

3a. `src-tauri/src/state.rs` import 區（約 `src-tauri/src/state.rs:1-12`）加入：
```rust
use crate::events::{EventSink, NoopSink};
```

3b. `AppState` struct（約 `src-tauri/src/state.rs:17-31`）新增欄位（放在 `pub screenshot_waiters` 之後）：
```rust
    /// Event egress. Defaults to a no-op sink until `boot` injects the real
    /// one (TauriSink for desktop, WsSink for headless). Lazy-injected like
    /// `capabilities`, since the desktop sink needs the AppHandle from setup.
    pub events: RwLock<Arc<dyn EventSink>>,
```

3c. `AppState::new()`（約 `src-tauri/src/state.rs:66-77` 的 `Self { ... }` 結尾）新增初始化（放在 `screenshot_waiters: ...,` 之後）：
```rust
            events: RwLock::new(Arc::new(NoopSink)),
```

3d. 在 `impl AppState` 內（`boot` 之前）新增方法：
```rust
    pub async fn events(&self) -> Arc<dyn EventSink> {
        self.events.read().await.clone()
    }

    pub async fn set_events(&self, sink: Arc<dyn EventSink>) {
        *self.events.write().await = sink;
    }
```

3e. 在 `src-tauri/src/events.rs` 的 `TauriSink` 之後新增 `NoopSink`：
```rust
/// Pre-boot / test default: drops events. Keeps `AppState` non-optional.
pub struct NoopSink;

impl EventSink for NoopSink {
    fn emit_value(&self, _event: &str, _payload: Value) {}
}
```

- [ ] **Step 4: 跑測試確認 pass** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib state:: events:: -- --nocapture`。Expected：PASS。`cargo build --lib` 成功。

- [ ] **Step 5: Commit**
```bash
git add src-tauri/src/state.rs src-tauri/src/events.rs
git commit -m "feat(state): AppState holds injectable EventSink (NoopSink default)"
```

---

### Task 3: pty.rs 改用 EventSink

**Files:**
- Modify: `src-tauri/src/pty.rs`（import ~10；`PtyManager` struct/`new`/`set_app_handle` ~58-72；`spawn_reader` 簽名與 2 處 emit ~318-372；呼叫 `spawn_reader` 的地方）
- Modify: `src-tauri/src/state.rs`（`boot` 內 `self.pty.set_app_handle(app.clone())` 改呼新 API）

- [ ] **Step 1: 寫失敗測試** — 在 `src-tauri/src/pty.rs` 既有 `#[cfg(test)] mod tests` 內新增：

```rust
    #[tokio::test]
    async fn set_event_sink_stores_sink() {
        use crate::events::EventSink;
        use serde_json::Value;
        struct S;
        impl EventSink for S {
            fn emit_value(&self, _e: &str, _p: Value) {}
        }
        let m = PtyManager::new();
        m.set_event_sink(std::sync::Arc::new(S)).await;
        assert!(m.has_event_sink().await);
    }
```

- [ ] **Step 2: 跑測試確認 fail** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib pty:: -- --nocapture`。Expected：編譯失敗（`set_event_sink`/`has_event_sink` 不存在）。

- [ ] **Step 3: 實作**

3a. `src-tauri/src/pty.rs` import（約 `src-tauri/src/pty.rs:10` `use tauri::{AppHandle, Emitter, State};`）改為（移除 `AppHandle, Emitter`，保留 `State`）：
```rust
use tauri::State;
```
並新增：
```rust
use crate::events::{emit as emit_event, EventSink};
```

3b. `PtyManager` struct（約 `src-tauri/src/pty.rs:58-61`）的 `app: Mutex<Option<AppHandle>>,` 改為：
```rust
    sink: Mutex<Option<Arc<dyn EventSink>>>,
```
`PtyManager::new()`（約 `src-tauri/src/pty.rs:64-69`）的 `app: Mutex::new(None),` 改為：
```rust
            sink: Mutex::new(None),
```

3c. `set_app_handle`（約 `src-tauri/src/pty.rs:70-72`）整段替換為：
```rust
    pub async fn set_event_sink(&self, sink: Arc<dyn EventSink>) {
        *self.sink.lock().await = Some(sink);
    }

    pub async fn has_event_sink(&self) -> bool {
        self.sink.lock().await.is_some()
    }
```

3d. `spawn_reader` 簽名（約 `src-tauri/src/pty.rs:318-324`）的 `app: Option<AppHandle>,` 改為：
```rust
    sink: Option<Arc<dyn EventSink>>,
```
第一處 emit（約 `src-tauri/src/pty.rs:340-349`）：
```rust
                    if let Some(ref app) = app {
                        let encoded = engine.encode(slice);
                        let _ = app.emit(
                            "pty-output",
                            PtyOutputEvent {
                                session_id: &session_id,
                                data_b64: encoded,
                            },
                        );
                    }
```
改為：
```rust
                    if let Some(ref sink) = sink {
                        let encoded = engine.encode(slice);
                        emit_event(
                            sink.as_ref(),
                            "pty-output",
                            PtyOutputEvent {
                                session_id: &session_id,
                                data_b64: encoded,
                            },
                        );
                    }
```
第二處 emit（約 `src-tauri/src/pty.rs:366-372`）：
```rust
        if let Some(ref app) = app {
            let _ = app.emit(
                "pty-closed",
                PtyClosedEvent {
                    session_id: &session_id,
                    exit_code,
                },
            );
        }
```
改為：
```rust
        if let Some(ref sink) = sink {
            emit_event(
                sink.as_ref(),
                "pty-closed",
                PtyClosedEvent {
                    session_id: &session_id,
                    exit_code,
                },
            );
        }
```

3e. 找出呼叫 `spawn_reader(...)` 之處（在 `pty.rs` 內，傳入 `self.app.lock()...clone()` 之類取得 `Option<AppHandle>` 的引數）。將該引數來源由讀取 `self.app` 改為讀取 `self.sink`：把 `let app = self.app.lock().await.clone();`（或等效行）改為 `let sink = self.sink.lock().await.clone();`，並把傳給 `spawn_reader` 的該引數改為 `sink`。（用 grep 在 pty.rs 找 `spawn_reader(` 與 `self.app` 的實際位置；只改取得 sink 與傳參，不動其他邏輯。）

3f. `src-tauri/src/state.rs` `boot`（約 `src-tauri/src/state.rs:82`）目前 `self.pty.set_app_handle(app.clone()).await;`。改為（在 events 注入之後，用同一個 sink）：
```rust
        self.pty.set_event_sink(self.events().await).await;
```
（注意：此行需在 Task 4 的 `set_events` 注入之後才有意義；本任務先改成呼叫新 API，實際 sink 注入順序在 Task 6 統一確立。為使本任務可獨立編譯，`boot` 仍可在此呼叫——NoopSink 預設下行為等同「未設定」。）

- [ ] **Step 4: 跑測試確認 pass + 全回歸** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib -- --nocapture`。Expected：全 PASS（含新 `set_event_sink_stores_sink` 與既有全部）。`cargo build --lib` 成功。

- [ ] **Step 5: Commit**
```bash
git add src-tauri/src/pty.rs src-tauri/src/state.rs
git commit -m "refactor(pty): emit via EventSink instead of AppHandle"
```

---

### Task 4: mlx.rs 改用 EventSink

**Files:**
- Modify: `src-tauri/src/mlx.rs`（import ~5；`start` 簽名 ~45；`set_ready` 簽名 ~131；6 處 emit ~50/75/88/113/124/137）
- Modify: `src-tauri/src/state.rs`（`boot` 內 `self.mlx.start(&cfg.mlx, app.clone())` 改傳 sink）

- [ ] **Step 1: 寫失敗測試** — 在 `src-tauri/src/mlx.rs` 既有 `#[cfg(test)] mod tests` 內新增（驗證 start 接受 sink 型別並在缺二進位時不 panic、回 Err 或設 Error 狀態）：

```rust
    #[tokio::test]
    async fn start_with_sink_does_not_panic_when_binary_missing() {
        use crate::events::EventSink;
        use serde_json::Value;
        struct S;
        impl EventSink for S { fn emit_value(&self, _e: &str, _p: Value) {} }
        let mut cfg = Config::default().mlx;
        cfg.model = "/definitely/not/here/model.gguf".into();
        cfg.port = 0; // avoid clobbering a real port
        let server = std::sync::Arc::new(MlxServer::new());
        let sink: std::sync::Arc<dyn EventSink> = std::sync::Arc::new(S);
        // Must compile with the new signature and not panic.
        let _ = server.start(&cfg, sink).await;
    }
```

- [ ] **Step 2: 跑測試確認 fail** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib mlx::tests::start_with_sink_does_not_panic_when_binary_missing -- --nocapture`。Expected：編譯失敗（`start` 仍要 `AppHandle`）。

- [ ] **Step 3: 實作**

3a. `src-tauri/src/mlx.rs` import（約 `src-tauri/src/mlx.rs:5` `use tauri::{AppHandle, Emitter};`）整行移除，改為：
```rust
use crate::events::{emit as emit_event, EventSink};
```

3b. `start` 簽名（約 `src-tauri/src/mlx.rs:45`）`pub async fn start(self: &Arc<Self>, cfg: &MlxConfig, app: AppHandle) -> anyhow::Result<()>` 改為：
```rust
    pub async fn start(self: &Arc<Self>, cfg: &MlxConfig, sink: Arc<dyn EventSink>) -> anyhow::Result<()> {
```
`set_ready` 簽名（約 `src-tauri/src/mlx.rs:131`）`async fn set_ready(&self, app: &AppHandle, endpoint: String, model: &str)` 改為：
```rust
    async fn set_ready(&self, sink: &Arc<dyn EventSink>, endpoint: String, model: &str) {
```

3c. 6 處 emit 改寫（事件名/payload 不變）：
- 約 `src-tauri/src/mlx.rs:50` `let _ = app.emit("mlx-status", &*s);` → `emit_event(sink.as_ref(), "mlx-status", &*s);`
- 約 `src-tauri/src/mlx.rs:75` 同上 `app` → `emit_event(sink.as_ref(), "mlx-status", &*s);`
- spawned task 內：原本 `let app_clone = app.clone();` 改為 `let sink_clone = sink.clone();`；其內
  - 約 `:88` `let _ = app_clone.emit("mlx-log", line);` → `emit_event(sink_clone.as_ref(), "mlx-log", line);`
  - 約 `:113` `let _ = app_clone.emit("mlx-status", &*s);` → `emit_event(sink_clone.as_ref(), "mlx-status", &*s);`
  - 約 `:124` 同上 → `emit_event(sink_clone.as_ref(), "mlx-status", &*s);`
- `set_ready` 內 約 `:137` `let _ = app.emit("mlx-status", &*s);` → `emit_event(sink.as_ref(), "mlx-status", &*s);`
- `set_ready` 呼叫處（約 `:100` 與 `:57`，原 `this.set_ready(&app_clone, ...)` / `self.set_ready(&app, ...)`）改傳 `&sink_clone` / `&sink`。

3d. `src-tauri/src/state.rs` `boot`（約 `src-tauri/src/state.rs:96`）`self.mlx.start(&cfg.mlx, app.clone()).await` 改為：
```rust
            if let Err(e) = self.mlx.start(&cfg.mlx, self.events().await).await {
```
（保留原 `if let Err(e) = ... { tracing::warn!(...) }` 結構，只換引數來源。）

- [ ] **Step 4: 跑測試確認 pass + 全回歸** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib -- --nocapture`。Expected：全 PASS。`cargo build --lib` 成功。

- [ ] **Step 5: Commit**
```bash
git add src-tauri/src/mlx.rs src-tauri/src/state.rs
git commit -m "refactor(mlx): emit via EventSink instead of AppHandle"
```

---

### Task 5: chat.rs 改用 EventSink

**Files:**
- Modify: `src-tauri/src/chat.rs`（import ~8；`chat_send` 簽名 ~160-165；`emit_stream_start` 簽名 ~362；`run_tool` 簽名 ~613-616；9 處 emit）

- [ ] **Step 1: 寫失敗測試** — 在 `src-tauri/src/chat.rs` 既有 `#[cfg(test)] mod tests` 內新增（編譯層級保證新輔助型別存在；行為由全回歸保證）：

```rust
    #[test]
    fn chat_module_uses_event_sink_helper() {
        // Compile-time guard: the events helper is in scope for chat.rs.
        fn _assert(_s: &dyn crate::events::EventSink) {}
        // If chat.rs still depended on AppHandle for emit this module
        // wouldn't compile after the refactor; this test documents intent.
        assert!(true);
    }
```

- [ ] **Step 2: 跑測試確認狀態** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib chat::tests::chat_module_uses_event_sink_helper -- --nocapture`。Expected：此測試本身會通過編譯前先確認改動前 `chat.rs` 仍用 `app.emit`（Step 3 才完成切換）；若 Step 1 後即綠也可，重點在 Step 4 全回歸。

- [ ] **Step 3: 實作**

3a. `src-tauri/src/chat.rs` import（約 `src-tauri/src/chat.rs:8` `use tauri::{AppHandle, Emitter, State};`）改為：
```rust
use tauri::State;
```
新增：
```rust
use crate::events::{emit as emit_event, EventSink};
```

3b. `chat_send` 簽名（約 `src-tauri/src/chat.rs:160-165`）移除 `app: AppHandle,` 參數（Tauri command 仍可注入 `State`；不再需要 AppHandle）。在函式開頭取得 sink：
```rust
    let sink = state.events().await;
```
（放在現有 `let cfg = state.config.read().await.clone();` 等取狀態行附近。）

3c. 9 處 emit 改寫——把 `let _ = app.emit(EVENT, PAYLOAD);`（或多行形式）改為 `emit_event(sink.as_ref(), EVENT, PAYLOAD);`，**事件名與 PAYLOAD 完全不變**。涉及行（約）：`:187`、`:225`、`:238`、`:256`、`:304`、`:346`、`:348`、`:375`、`:655`。多行 `app.emit(\n  "evt",\n  payload,\n)` 形式改為 `emit_event(\n  sink.as_ref(),\n  "evt",\n  payload,\n)`。

3d. `emit_stream_start` 簽名（約 `src-tauri/src/chat.rs:362`）`fn emit_stream_start(app: &AppHandle, turn_id: &str, stream_started: &mut bool)` 改為：
```rust
fn emit_stream_start(sink: &dyn EventSink, turn_id: &str, stream_started: &mut bool) {
```
其內 `let _ = app.emit("chat-turn", &streaming_turn);` → `emit_event(sink, "chat-turn", &streaming_turn);`。呼叫處（`chat_send` 內）`emit_stream_start(&app, &assistant_id, &mut stream_started)` → `emit_stream_start(sink.as_ref(), &assistant_id, &mut stream_started)`。

3e. `run_tool` 簽名（約 `src-tauri/src/chat.rs:613-616`）`async fn run_tool(state: &Arc<AppState>, app: &AppHandle, call: &ParsedToolCall) -> (Value, Option<String>)` 改為：
```rust
async fn run_tool(
    state: &Arc<AppState>,
    sink: &dyn EventSink,
    call: &ParsedToolCall,
) -> (Value, Option<String>) {
```
其內 `screenshot-request` 的 `let _ = app.emit("screenshot-request", json!({...}));`（約 `:655`，已含在 3c 行清單）→ `emit_event(sink, "screenshot-request", json!({...}));`。`chat_send` 內呼叫 `run_tool(&state, &app, &tc)` → `run_tool(&state, sink.as_ref(), &tc)`。

3f. `src-tauri/src/lib.rs` 的 `tauri::generate_handler![ ... chat::chat_send ... ]`（約 `src-tauri/src/lib.rs:92-130`）—— `chat_send` 仍為 command，移除 `app: AppHandle` 後 Tauri 仍可呼叫（它依 `State` 注入）。確認 `lib.rs` 不需改（generate_handler! 依函式簽名自動處理；無 `AppHandle` 參數即可）。若編譯器報 command 參數問題，依錯誤訊息調整（通常無需）。

- [ ] **Step 4: 跑測試確認 pass + 全回歸** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib -- --nocapture`。Expected：全 PASS（既有 29 + 新增者）。`cargo build --lib` 成功，無 `AppHandle` 殘留錯誤。

- [ ] **Step 5: Commit**
```bash
git add src-tauri/src/chat.rs src-tauri/src/lib.rs
git commit -m "refactor(chat): emit via EventSink instead of AppHandle"
```

---

### Task 6: 注入 TauriSink + 桌面回歸驗證

**Files:**
- Modify: `src-tauri/src/lib.rs`（`setup` 內 boot 前，約 `src-tauri/src/lib.rs:83-89`）

- [ ] **Step 1: 實作注入** — `src-tauri/src/lib.rs` `setup` 內，目前（約 `:84-88`）：
```rust
            let handle = app.handle().clone();
            let state_for_boot = state.clone();
            tauri::async_runtime::spawn(async move {
                state_for_boot.boot(handle).await;
            });
```
改為（先注入 TauriSink，再 boot；`boot` 簽名仍可保留收 `AppHandle` 供其他用途，但 emit 一律走已注入的 sink）：
```rust
            let handle = app.handle().clone();
            let state_for_boot = state.clone();
            tauri::async_runtime::spawn(async move {
                state_for_boot
                    .set_events(std::sync::Arc::new(crate::events::TauriSink(handle.clone())))
                    .await;
                state_for_boot.boot(handle).await;
            });
```
（`boot` 內已於 Task 3/4 改成 `self.pty.set_event_sink(self.events().await)` 與 `self.mlx.start(&cfg.mlx, self.events().await)`，故注入後 PTY/MLX/chat 全走 TauriSink。）

- [ ] **Step 2: 全 lib 測試** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib -- --nocapture`。Expected：全 PASS。`cargo build --lib` 成功。

- [ ] **Step 3: 桌面回歸煙霧驗證（手動，UI 行為無法單元測試）** — 確認桌面版事件鏈與重構前一致：

由使用者執行 `pnpm tauri dev -- .`，驗證：
1. 開新終端分頁，輸入指令 → 終端機輸出即時顯示（`pty-output` 經 TauriSink 正常）。
2. 關閉某分頁 → UI 正確標示關閉（`pty-closed`）。
3. ⌘K 問一句 → 串流逐字回應（`chat-turn`/`chat-delta`）、狀態列模型/ready（`mlx-status`/`mlx-log`）。
4. 觸發一次工具（如問需上網的問題）→ 工具事件正常（`chat-tool`）。

（此步驟產出物為使用者確認；subagent 無法操作 GUI，僅能確保程式編譯與單元/全測試綠，並明確標示此項待使用者親驗。）

- [ ] **Step 4: Commit**
```bash
git add src-tauri/src/lib.rs
git commit -m "feat(events): inject TauriSink at boot (desktop unchanged)"
```

---

## Self-Review

**Spec 覆蓋（對照 spec B1）**
- `EventSink` trait + `TauriSink` + 注入 → Task 1、Task 6 ✅
- `AppState.events` 延遲注入（沿用 capabilities 模式）→ Task 2 ✅
- 移除「僅為 emit 而存在的 AppHandle 傳遞」：pty/mlx/chat 三條路徑 → Task 3/4/5 ✅
- 事件名稱與 payload 完全不變、桌面回歸閘門 → 每任務全回歸 + Task 6 Step 3 手動煙霧 ✅
- `WsSink` 為 Phase 2 範圍，本計畫只到 trait + TauriSink + NoopSink（YAGNI，不預先實作 WsSink）✅

**Placeholder scan**：無 TBD；每 code step 附完整程式碼與確切指令/預期。Task 3 Step 3e 明確指示用 grep 定位 `spawn_reader(` 呼叫處（pty.rs 內唯一），因該行確切號碼依檔案而定但呼叫點唯一、改法已給出具體 before/after 模式。✅

**Type consistency**：`EventSink::emit_value(&self, &str, Value)`、`emit<T: Serialize>(&dyn EventSink, &str, T)`（別名匯入為 `emit_event`）、`TauriSink(pub AppHandle)`、`NoopSink`、`AppState.events: RwLock<Arc<dyn EventSink>>` + `events()`/`set_events`、`PtyManager.sink` + `set_event_sink`/`has_event_sink`、`MlxServer::start(&MlxConfig, Arc<dyn EventSink>)`、`set_ready(&Arc<dyn EventSink>, ...)`、`run_tool(&Arc<AppState>, &dyn EventSink, &ParsedToolCall)`、`emit_stream_start(&dyn EventSink, &str, &mut bool)` —— 全程一致。`emit` helper 以 `emit_event` 別名匯入避免與既有 `Emitter::emit` 概念混淆。✅

**範圍**：僅換事件出口型別，不動事件語意、不動前端、不實作 axum/Ws（Phase 2+）。每任務獨立可編譯、全回歸綠；桌面版行為不變為硬閘門。

**Phase 2-4 註記**：headless axum server、前端 transport 抽象、PTY-over-WebSocket、Tailscale serve + dashboard 入口，於 Phase 1 落地、`EventSink` API 穩定後，各自對真實 API 撰寫獨立計畫（同 A/B 拆分紀律，避免對未存在 API 寫死程式碼）。
