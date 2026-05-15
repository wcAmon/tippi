# Tippi °˘°

一個跑在 Mac 上的輕量終端 + 檔案瀏覽 + AI 助手桌面 app。**不是 IDE**，沒有 editor、沒有 git UI、沒有 extension 系統 — 故意保持很小。

## 它是什麼

- **多分頁終端**：用 PTY 跑真的 shell，xterm.js 顯示。完整支援 TUI（claude、codex、vim、htop、k9s）
- **tmux-like 持久化**：關掉視窗 PTY 不死。視窗只是隱藏，從 tray 重開就能繼續
- **檔案瀏覽**：左側檔案樹，純瀏覽用
- **Tippi 助手**：底部一條狀態列，按 `⌘K` 召喚聊天 modal。Esc 收起
  - 本機 LLM：`unsloth/gemma-4-E4B-it-UD-MLX-4bit`（透過 `mlx_lm.server`）
  - 個性：傻傻可愛、知道自己笨
  - 工具：peek terminal、一次性 read-only shell command、送文字到既有 terminal、存/找筆記、Tavily web search
  - **救兵機制**：難題會自動呼叫 `claude` 或 `codex` CLI

## 第一次安裝

```bash
# 1. MLX VLM server（Gemma 4 是多模態模型，必須用 mlx-vlm 不是 mlx-lm）
uv tool install --python 3.12 mlx-vlm
# mlx_vlm.server 會放到 ~/.local/bin/，Tippi 啟動時自動偵測這裡

# （如果你之後只想跑純文字模型也可裝 mlx-lm，Tippi 會自動 fallback）

# 2. 前端
cd tippi
pnpm install

# 3. （可選）裝 claude / codex CLI 讓 Tippi 有救兵
pnpm add -g @anthropic-ai/claude-code
pnpm add -g @openai/codex
```

## 設定 Tavily（網頁搜尋用）

```bash
export TAVILY_API_KEY=tvly-xxx
```

或在第一次啟動後編輯 `~/Library/Application Support/Tippi/config.toml`，把 `search.tavily_api_key` 填進去。

## 啟動

開發模式（推薦先用這個試）：
```bash
cd tippi
pnpm tauri dev
```

指定工作資料夾啟動（推薦日常使用這個心智模型）：
```bash
cd tippi
pnpm tauri dev -- .
# 或
pnpm tauri dev -- --workspace /path/to/project
```

有指定資料夾時，Tippi 會把它當成 active workspace：檔案樹、第一個 shell、之後新開的 Claude/Codex terminal 都會從這個資料夾開始。

未來打包後會提供薄 CLI shim，目標使用方式會是：
```bash
tippi .
tippi --workspace /path/to/project
```

第一次跑會做：
1. 編譯 Rust（5-10 分鐘，後續 incremental 很快）
2. 啟動 Vite dev server
3. 開啟 Tauri 視窗
4. 後端 spawn `python3 -m mlx_lm.server`，會下載 Gemma 4 E4B 4-bit 模型（~3GB，下載一次）

打包成可雙擊的 `.app`：
```bash
pnpm tauri build
```
產出在 `src-tauri/target/release/bundle/macos/Tippi.app`。

## 快捷鍵

| 鍵 | 動作 |
|---|---|
| `⌘K` | 召喚 Tippi |
| `Esc` | 收起 Tippi |
| `Enter` / `Shift+Enter` | 送出 / 換行（在 Tippi 輸入框） |
| 點 `+ 按鈕` | 新終端（shell / Claude TUI / Codex TUI） |

## 設定檔位置

- `~/Library/Application Support/Tippi/config.toml` — 設定
- `~/Library/Application Support/Tippi/notes/` — 筆記（markdown）

## 換模型

編輯 `config.toml` 的 `mlx.model`，可以指向任何 mlx-community 模型，例如：
```toml
[mlx]
model = "mlx-community/Qwen3.5-9B-4bit"
```

## 已知限制

- macOS only（MLX 限 Apple Silicon）
- Tippi 是 4B 小模型，複雜任務都會 delegate 給 claude/codex（這是設計）
- 沒有編輯器、沒有 git、沒有 LSP（這也是設計）
- icons 目前是粉紅色 placeholder，要替換的話放新 PNG 到 `src-tauri/icons/`
