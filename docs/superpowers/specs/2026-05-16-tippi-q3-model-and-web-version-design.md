# Tippi：本機 Q3 模型 + Tailscale 網頁版 — 設計文件

- 日期：2026-05-16
- 狀態：已通過 brainstorming，待使用者審閱後進入實作計畫
- 工作目錄：`/Users/wake/Desktop/tippi`

## 目標

1. 讓桌面版 Tippi 改用本機已有的 Q3 GGUF 模型
   （`/Users/wake/Desktop/gemma-chat/models/gguf/gemma-4-26B-A4B-it-UD-Q3_K_M.gguf`）。
2. 在不放棄桌面版的前提下，新增一個 headless 網頁版（全功能平價：終端機 + 檔案瀏覽 + AI 助手），
   透過 Tailscale 在 tailnet 上可達。
3. 在現有的 Tailscale 首頁 dashboard（`monkeyday.tail8e3f79.ts.net`）加一個進入 Tippi 網頁版的入口。

## 已確認的關鍵決策

| 決策點 | 結論 |
|---|---|
| Q3 模型如何被 Tippi 使用 | 改造 Tippi：偵測 `model` 為 `.gguf` 路徑時，自己 spawn `llama-server`（非 MLX） |
| 網頁版範圍 | 全功能平價：終端機（PTY）+ 檔案瀏覽 + AI 助手 |
| Tailscale 路由 | 同主機不同 port（`:8443`），tailnet-only，**不開 funnel** |
| 啟動模型 | headless serve 模式為主（方案 A）；桌面版與網頁版並存 |
| llama-server 共享 | 桌面/網頁共享同一個 llama-server，沿用既有 probe 邏輯 |

## 背景事實（探索結果）

- Tippi 是 Tauri 2 app：Rust 後端 + React/Vite 前端。前端 100% 透過 Tauri IPC
  （`@tauri-apps/api` 的 `invoke()` / `listen()`，集中在 `src/api/tauri.ts`）與後端溝通。
- 後端 `mlx.rs` spawn `mlx_vlm.server` / `mlx_lm.server`（OpenAI 相容）於 `127.0.0.1:18080`；
  `chat.rs` 用 OpenAI wire format，呼 `/v1/chat/completions`、probe `/v1/models`。
- `mlx.rs` 已有「若目標 port 上已有人服務，直接視為 ready」的邏輯（既有 probe），
  這是「共享同一個模型 server」與「llama-server 已在跑就共用」的基礎。
- Q3 模型是 **GGUF**（llama.cpp 格式），`mlx_*.server` 讀不了；需 `llama-server`。
  既有參考腳本：`~/Desktop/monkey-university/monkey-trend/scripts/start_gemma_26b_q3_gguf_server.sh`
  （`llama-server --jinja --gpu-layers 999 --ctx-size 16384 --cache-type-k q4_0 --cache-type-v q4_0`）。
- `config.rs` 已會從 `.env` 讀 `TAVILY_API_KEY`；`.env` 內 key 已存在 → Tavily 零改動可用。
- 本機 MagicDNS 名稱：`monkeyday.tail8e3f79.ts.net`。`tailscale serve` 現況：
  `https://monkeyday.tail8e3f79.ts.net/`（tailnet only）代理到 `127.0.0.1:8765`
  ＝ FastAPI dashboard（`~/Desktop/monkey-university/dashboard/`，`dashboard.app:app`，側邊 nav 為模板渲染）。
- PATH 上沒有 `tailscale`；用 `/Applications/Tailscale.app/Contents/MacOS/Tailscale`。

## 架構原則

兩條抽象線，貫穿整個設計：

1. **後端：payload 不變，只換出口。** 既有 emit 的事件名稱與 payload 結構完全不動，
   只是出口從 Tauri 事件匯流排抽象成 `EventSink`，可餵 Tauri 或 WebSocket。
2. **前端：對外介面不變，只換底層傳輸。** `src/api/tauri.ts` 對外的
   `pty/chat/files/notes/...` 物件簽名完全不變，底層改走 transport 抽象，
   依環境選 Tauri IPC 或 HTTP+WebSocket。所有 React 元件零改動。

Tauri 的 `listen()` 本來就是全域訂閱（元件自行用 `session_id`/`turn_id` 過濾），
所以 WebSocket 端用單一全域 broadcast 即與現狀對等，前端過濾邏輯不變。

---

## 子專案 A：本機 Q3 模型上線（桌面版）

小、零前端改動、可立即驗證。**先做完並驗證再進子專案 B。**

### A1. backend 自動偵測（`config.rs`）

- 不新增使用者要填的設定欄位；用既有 `MlxConfig.model` 判斷 backend：
  - `model` 以 `.gguf` 結尾且該檔案存在 → llama-server backend
  - 否則 → 既有 mlx backend（行為與向後相容性不變）
- 預設 `config.toml` 值不改（保留 `unsloth/gemma-4-E4B-it-UD-MLX-4bit` 給無本機模型者）。

### A2. spawn 分支（`mlx.rs`）

- `build_mlx_command()` 依偵測到的 backend 分支：
  - llama backend：
    `llama-server --model <gguf> --host <host> --port <port> --jinja
    --gpu-layers 999 --ctx-size 16384 --cache-type-k q4_0 --cache-type-v q4_0`
  - mlx backend：維持現狀。
- `enriched_path()` 已含 `/opt/homebrew/bin`，`llama-server` 可被 `locate_binary` 找到；
  若找不到，錯誤訊息提示 `brew install llama.cpp`。
- probe 邏輯（既有「port 上已有人服務就 ready」）不動 → 自動支援共享既有 llama-server。

### A3. 狀態/錯誤文案泛化

- `MlxStatus` 與錯誤訊息不寫死「mlx-lm」字樣；偵測為 llama backend 時，
  提示文案改講 `llama-server` 與 `brew install llama.cpp`。

### A4. 設定值套用

- 編輯 `~/Library/Application Support/Tippi/config.toml`：
  `mlx.model = "/Users/wake/Desktop/gemma-chat/models/gguf/gemma-4-26B-A4B-it-UD-Q3_K_M.gguf"`。
- Tavily：零改動（`.env` 已有 key，`config.rs` 已會讀）。

### A5. 驗證（Phase 0）

`pnpm tauri dev -- .` 後確認：
- `llama-server` 被 spawn（或共用既有），`/v1/models` 通；
- ⌘K 聊天有串流回應；
- `web_search` 工具能呼叫 Tavily 成功。

---

## 子專案 B：headless 網頁版 + Tailscale 入口

### B1. 事件出口抽象（核心重構）

- 新增 trait `EventSink { fn emit(&self, event: &str, payload: serde_json::Value) }`。
- 實作：
  - `TauriSink(AppHandle)` → `app.emit(event, payload)`
  - `WsSink(tokio::sync::broadcast::Sender<ServerEvent>)` → 廣播
    `ServerEvent { event: String, payload: Value }`
- `AppState` 新增 `events: Arc<dyn EventSink + Send + Sync>`，啟動時依模式注入。
- 將 `chat.rs` / `pty.rs` / `mlx.rs` 中所有 `app.emit(...)` 改為 `state.events.emit(...)`，
  移除僅為 emit 而存在的 `AppHandle` 參數。事件名稱與 payload **完全不變**。
- 回歸閘門：桌面版（Tauri 模式）所有事件行為與重構前完全一致。

### B2. headless serve 模式 + axum server

- `lib.rs` / `main.rs` 解析 CLI：`tippi serve [--port 1421] [--host 127.0.0.1]`
  → 走 `serve_main()`，不建立 Tauri 視窗。
- `serve_main()`：
  - 用與 Tauri `setup` 相同的建構子組 `Arc<AppState>`，`events = WsSink`；
  - 呼相同的 `MlxServer::start`（probe → 若 llama-server 已在跑就共用，
    不重複載入模型）。
- axum Router（**只綁 `127.0.0.1`**）：
  - `GET /*` → 服務編譯好的 SPA。先從磁碟解析（相對 binary/cwd 的 `dist/`）；
    `rust-embed` 內嵌列為日後硬化選項，非 v1。
  - `POST /api/cmd/:name` → 通用命令分派，對應與 Tauri command 相同的邏輯函式
    （`chat_send`、`pty_open`、`pty_close`、`pty_rename`、`pty_replay`、`fs_list`、
    `fs_read_text`、`fs_write_text`、`fs_home`、`notes_*`、`checkpoint_*`、
    `config_get`、`config_set`、`capabilities_*`、`mlx_status`、`shell_run`、
    `workspace_startup`、`screenshot_response`）。request/response 皆 JSON，
    語意對等 Tauri `invoke(name, args)`。
  - `GET /api/ws`（WebSocket）：
    - server→client：訂閱 broadcast bus，推送所有事件
      （`pty-output`、`pty-closed`、`chat-turn`、`chat-delta`、`chat-tool`、
      `mlx-status`、`mlx-log`、`screenshot-request`）為 `{event, payload}` JSON 幀。
    - client→server：延遲敏感的控制幀 —— PTY 輸入與 resize
      （`{op:"pty_write", session_id, data}` / `{op:"pty_resize", session_id, rows, cols}`），
      server 端呼既有 `state.pty.write/resize`。其餘非串流命令走 `POST /api/cmd`。
  - `GET /api/file?path=<abs>` → `convertFileSrc` 的 web 對應（檔案預覽用）。

### B3. 前端傳輸抽象

- 新增 `src/api/transport.ts`：
  - `tauriTransport`：`invoke`/`listen` 維持現狀。
  - `webTransport`：
    - `invoke(name, args)` → `POST /api/cmd/:name`，body 為 args，回 JSON；
    - `listen(event, cb)` → 訂閱單一共用 WS，依 `event` 名稱過濾後回呼；
    - PTY 輸入/resize → 走共用 WS 控制幀。
  - 環境偵測：`window.__TAURI_INTERNALS__` 存在 → Tauri，否則 web。
  - WS URL 由 `window.location` 推導（dev：`ws://localhost:1421/api/ws`；
    tailnet：`wss://monkeyday.tail8e3f79.ts.net:8443/api/ws`），**不可寫死**。
- `src/api/tauri.ts` 內部改呼 `transport.invoke/listen`；
  對外公開的 `pty/chat/files/notes/checkpoints/capabilities/settings/workspace`
  物件與所有 `on*` 函式簽名**完全不變** → React 元件零改動。
- `convertFileSrc`：web 端回傳 `/api/file?path=` URL。

### B4. PTY bridge

- 輸出：`pty.rs` 既有 `pty-output {session_id, data_b64}` / `pty-closed`
  經 `WsSink` 原樣抵達瀏覽器，xterm.js 照寫。邏輯完全重用。
- 輸入/resize：web transport 經共用 WS 控制幀 → server 呼既有 `state.pty.write/resize`
  （per-keystroke 走 WS，不走 HTTP，避免延遲）。
- 重連：web client 掛載時呼既有 `pty_replay` 重畫 scrollback（沿用桌面版做法）。
- screenshot：`screenshot-request` 經 WS → 瀏覽器截 xterm canvas →
  `POST /api/cmd/screenshot_response` 回送。與桌面版對稱，後端邏輯重用。

### B5. Tailscale 接線

- 一次性設定（用 `/Applications/Tailscale.app/Contents/MacOS/Tailscale`）：
  ```
  tailscale serve --bg --https=8443 http://127.0.0.1:1421
  ```
  → `https://monkeyday.tail8e3f79.ts.net:8443` 代理到 headless server。
  現有 dashboard（預設 `:443 /`）完全不受影響；serve 設定持久化於 tailscaled，一次即可。
- tailscale serve 為反向代理，透通 WebSocket upgrade，`/api/ws` 正常運作。

### B6. Dashboard 入口（跨專案，需單獨確認）

- 首頁 nav 在 `~/Desktop/monkey-university/dashboard/`（FastAPI `dashboard.app:app`）。
- 改動：在側邊 nav 加一條指向 `https://monkeyday.tail8e3f79.ts.net:8443/` 的絕對連結。
- **此為 Tippi 專案目錄外的另一個 repo**：實作時先檢查 nav 是 Jinja 模板／硬寫 HTML／
  nav 設定清單，再做最小改動。動手前需向使用者單獨確認（跨 repo 變更）。

### B7. 安全（已知並接受的取捨）

- axum 只綁 `127.0.0.1`；對外只靠 tailscale serve，**tailnet-only，絕不開 funnel**。
- tailnet 內全為使用者自有裝置（`greenamon83@`）→ tailnet ACL 即存取邊界。
- 網頁版含完整 shell/終端機；tailnet 上 web client 等同桌面使用者權限。
  對單人 tailnet 接受此風險，明確記錄。
- v1 不加 app 層認證；日後硬化選項：校驗 tailscale serve 注入的身分 header
  （`Tailscale-User-Login`）。非 v1。
- 同源（SPA 由同一 axum 服務）→ 無 CORS 問題；僅 dev 模式
  （Vite `:1420` / server `:1421`）需 Vite proxy 或 localhost-only CORS，實作時處理。

## 分階段交付

| Phase | 內容 | 驗證 |
|---|---|---|
| 0（子專案 A） | `.gguf`→llama-server backend，桌面版用 Q3 | llama-server 起、chat 串流、Tavily 工具 |
| 1 | EventSink 抽象重構 | **回歸閘門**：桌面版行為完全不變 |
| 2 | headless axum：`tippi serve`、`/api/cmd`、WS 事件、serve SPA、前端 web transport | 瀏覽器 localhost 驗證 chat + 檔案 |
| 3 | PTY bridge：輸入/resize WS、replay、screenshot 往返 | 瀏覽器驗證終端機（含 vim/htop 等 TUI） |
| 4 | tailscale serve `:8443` + dashboard nav 連結 | 從其他 tailnet 裝置（手機/iPad）端到端 |

## 測試策略

- Rust 單元測試（沿用既有 `#[cfg(test)] mod tests` 風格）：
  - `.gguf` backend 偵測（含「副檔名對但檔案不存在 → 退回 mlx」）；
  - `EventSink` 分派（`TauriSink` / `WsSink` 行為）。
- Web transport 煙霧測試：`tippi serve` 後 curl `/api/cmd/*` 與 WS client。
- 每階段手動 e2e（UI 功能正確性無法單元測試，明確聲明需手動驗證；
  終端機需實測互動式 TUI 如 vim、htop）。

## 明確不做（YAGNI）

- 不開 Tailscale funnel（公網）。
- 不做 app 層帳號/密碼系統（tailnet 即邊界）。
- 不做獨立 MagicDNS 主機名稱／tsnet 嵌入。
- 不重寫任何後端業務邏輯（只加傳輸殼與事件出口抽象）。
- 不改桌面版既有 UX、不改前端元件。
- 不改 `config.toml` 預設值（只改使用者本機 config）。
