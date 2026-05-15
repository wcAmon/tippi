# Tippi 子專案 A：本機 Q3 模型上線（桌面版）Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 讓桌面版 Tippi 偵測 `model` 為 `.gguf` 路徑時自己 spawn `llama-server`，改用本機 Q3 GGUF 模型跑通聊天與 Tavily 工具。

**Architecture:** 用既有 `MlxConfig.model` 欄位判斷 backend（`.gguf` 且檔案存在 → llama-server，否則維持 MLX）。`mlx.rs` 依 backend 分支組指令；錯誤/狀態文案改成 backend-aware。零前端改動、向後相容。沿用 `mlx.rs` 既有 probe 邏輯（port 上已有 server 就共用）。

**Tech Stack:** Rust（Tauri 2 crate，`src-tauri/`）、`cargo test`、`llama-server`（llama.cpp，已裝於 `/opt/homebrew/bin/llama-server`）。

**Spec:** `docs/superpowers/specs/2026-05-16-tippi-q3-model-and-web-version-design.md`（子專案 A：A1–A5、Phase 0）

---

## File Structure

| 檔案 | 責任 | 變更 |
|---|---|---|
| `src-tauri/src/config.rs` | 設定模型 + backend 偵測 | 新增 `MlxBackend` enum 與 `MlxConfig::backend()` + 單元測試 |
| `src-tauri/src/mlx.rs` | spawn 推論 server | `build_mlx_command` 依 backend 分支；新增 `llama_args`/`build_llama_command`；原 body 改名 `build_mlx_native_command`；錯誤/安裝提示 backend-aware |
| `src-tauri/src/chat.rs` | 聊天入口 | 將「沒準備好」訊息泛化，不寫死 mlx 工具名 |
| `~/Library/Application Support/Tippi/config.toml` | 使用者本機設定（**不在 repo 內**） | 把 `mlx.model` 指向本機 Q3 GGUF |

所有變更都在既有檔案內，沿用既有 `#[cfg(test)] mod tests` 風格，無新增 crate 依賴。

---

### Task 1: config.rs — backend 偵測

**Files:**
- Modify: `src-tauri/src/config.rs`（在 `impl Config` 之前新增 enum 與 `impl MlxConfig`；測試加進既有 `#[cfg(test)] mod tests`，約 `src-tauri/src/config.rs:174-204`）

- [ ] **Step 1: 寫失敗測試**

在 `src-tauri/src/config.rs` 既有 `mod tests` 內（`use super::*;` 之後）新增：

```rust
    fn cfg_with_model(model: &str) -> MlxConfig {
        let mut c = Config::default().mlx;
        c.model = model.to_string();
        c
    }

    #[test]
    fn hf_repo_id_selects_mlx_backend() {
        assert_eq!(
            cfg_with_model("unsloth/gemma-4-E4B-it-UD-MLX-4bit").backend(),
            MlxBackend::Mlx
        );
    }

    #[test]
    fn gguf_extension_but_missing_file_falls_back_to_mlx() {
        assert_eq!(
            cfg_with_model("/no/such/model-Q3_K_M.gguf").backend(),
            MlxBackend::Mlx
        );
    }

    #[test]
    fn existing_gguf_file_selects_llama_backend() {
        let p = std::env::temp_dir().join("tippi_backend_test_model.gguf");
        std::fs::write(&p, b"x").unwrap();
        let got = cfg_with_model(p.to_str().unwrap()).backend();
        std::fs::remove_file(&p).ok();
        assert_eq!(got, MlxBackend::Llama);
    }
```

- [ ] **Step 2: 跑測試確認 fail**

Run: `cd src-tauri && cargo test --lib config:: -- --nocapture`
Expected: 編譯失敗（`MlxBackend` 未定義、`backend` method 不存在）。首次編譯 Tauri crate 約 5–10 分鐘。

- [ ] **Step 3: 實作最小程式碼**

在 `src-tauri/src/config.rs` 中 `#[derive(Debug, Clone, Serialize, Deserialize)] pub struct MlxConfig { ... }`（約 `src-tauri/src/config.rs:17-28`）**之後**新增：

```rust
/// Which local inference server to launch for `MlxConfig.model`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MlxBackend {
    /// mlx_vlm.server / mlx_lm.server (HF repo id or MLX safetensors dir).
    Mlx,
    /// llama.cpp's `llama-server` (a `.gguf` file mlx_*.server cannot read).
    Llama,
}

impl MlxConfig {
    /// A `model` pointing at an existing `.gguf` file is llama.cpp format —
    /// the MLX servers can't load it, so launch `llama-server` instead.
    /// Anything else (HF repo id, MLX safetensors dir) stays on MLX.
    pub fn backend(&self) -> MlxBackend {
        let m = self.model.trim();
        let is_gguf = m.to_ascii_lowercase().ends_with(".gguf")
            && std::path::Path::new(m).is_file();
        if is_gguf { MlxBackend::Llama } else { MlxBackend::Mlx }
    }
}
```

- [ ] **Step 4: 跑測試確認 pass**

Run: `cd src-tauri && cargo test --lib config:: -- --nocapture`
Expected: PASS（含 `existing_gguf_file_selects_llama_backend`、`gguf_extension_but_missing_file_falls_back_to_mlx`、`hf_repo_id_selects_mlx_backend` 與既有 dotenv 測試）。

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/config.rs
git commit -m "feat(config): detect .gguf model path and select llama backend"
```

---

### Task 2: mlx.rs — llama-server spawn 分支

**Files:**
- Modify: `src-tauri/src/mlx.rs`（`build_mlx_command` 約 `src-tauri/src/mlx.rs:204-234`；測試加進既有 `#[cfg(test)] mod tests`）
- 既有 `mod tests` 目前在 `src-tauri/src/chat.rs`/`config.rs`。`mlx.rs` 目前**沒有** test mod，本任務新增一個。

- [ ] **Step 1: 寫失敗測試**

在 `src-tauri/src/mlx.rs` 檔案**最末**新增：

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn llama_args_includes_model_host_port_and_tuning() {
        let mut cfg = Config::default().mlx;
        cfg.model = "/tmp/x.gguf".into();
        cfg.host = "127.0.0.1".into();
        cfg.port = 18080;
        let args = llama_args(&cfg);
        let joined = args.join(" ");
        assert!(joined.contains("--model /tmp/x.gguf"), "got: {joined}");
        assert!(joined.contains("--host 127.0.0.1"), "got: {joined}");
        assert!(joined.contains("--port 18080"), "got: {joined}");
        assert!(joined.contains("--jinja"), "got: {joined}");
        assert!(joined.contains("--gpu-layers 999"), "got: {joined}");
        assert!(joined.contains("--ctx-size 16384"), "got: {joined}");
        assert!(joined.contains("--cache-type-k q4_0"), "got: {joined}");
        assert!(joined.contains("--cache-type-v q4_0"), "got: {joined}");
    }

    #[test]
    fn llama_args_appends_extra_args() {
        let mut cfg = Config::default().mlx;
        cfg.model = "/tmp/x.gguf".into();
        cfg.extra_args = vec!["--threads".into(), "8".into()];
        let args = llama_args(&cfg);
        assert!(args.join(" ").contains("--threads 8"));
    }
}
```

- [ ] **Step 2: 跑測試確認 fail**

Run: `cd src-tauri && cargo test --lib mlx:: -- --nocapture`
Expected: 編譯失敗（`llama_args` 未定義）。

- [ ] **Step 3: 實作最小程式碼**

3a. 在 `src-tauri/src/mlx.rs` 頂部 import 加上 `MlxBackend`。把
`use crate::config::MlxConfig;`（`src-tauri/src/mlx.rs:10`）改為：

```rust
use crate::config::{MlxBackend, MlxConfig};
```

3b. 將既有 `fn build_mlx_command(cfg: &MlxConfig) -> Command { ... }`
（`src-tauri/src/mlx.rs:204-234`）整段**改名**為 `build_mlx_native_command`
（函式 body 完全不動，只改函式名那一行）：

```rust
fn build_mlx_native_command(cfg: &MlxConfig) -> Command {
```

3c. 在 `build_mlx_native_command` **之前**新增 dispatcher 與 llama 實作：

```rust
/// Dispatch to the right inference server based on the configured model.
fn build_mlx_command(cfg: &MlxConfig) -> Command {
    match cfg.backend() {
        MlxBackend::Llama => build_llama_command(cfg),
        MlxBackend::Mlx => build_mlx_native_command(cfg),
    }
}

/// Args passed to `llama-server` (after the program name). Pure + testable.
/// Mirrors the proven settings from start_gemma_26b_q3_gguf_server.sh.
fn llama_args(cfg: &MlxConfig) -> Vec<String> {
    let mut a = vec![
        "--model".into(), cfg.model.clone(),
        "--host".into(), cfg.host.clone(),
        "--port".into(), cfg.port.to_string(),
        "--jinja".into(),
        "--gpu-layers".into(), "999".into(),
        "--ctx-size".into(), "16384".into(),
        "--cache-type-k".into(), "q4_0".into(),
        "--cache-type-v".into(), "q4_0".into(),
    ];
    a.extend(cfg.extra_args.iter().cloned());
    a
}

fn build_llama_command(cfg: &MlxConfig) -> Command {
    let mut cmd = match locate_binary("llama-server") {
        Some(path) => Command::new(path),
        None => Command::new("llama-server"),
    };
    for arg in llama_args(cfg) {
        cmd.arg(arg);
    }
    cmd.env("PATH", enriched_path());
    cmd
}
```

- [ ] **Step 4: 跑測試確認 pass**

Run: `cd src-tauri && cargo test --lib mlx:: -- --nocapture`
Expected: PASS（`llama_args_includes_model_host_port_and_tuning`、`llama_args_appends_extra_args`）。

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/mlx.rs
git commit -m "feat(mlx): spawn llama-server for .gguf models"
```

---

### Task 3: backend-aware 錯誤/安裝提示

**Files:**
- Modify: `src-tauri/src/mlx.rs`（spawn 失敗訊息 `src-tauri/src/mlx.rs:68-70`；process exited 訊息 `src-tauri/src/mlx.rs:108-112`；新增 `install_hint`）
- Modify: `src-tauri/src/chat.rs`（「還沒準備好」訊息 `src-tauri/src/chat.rs:166-170`）

- [ ] **Step 1: 寫失敗測試**

在 `src-tauri/src/mlx.rs` 的 `mod tests`（Task 2 新增的那個）內追加：

```rust
    #[test]
    fn install_hint_is_backend_aware() {
        let mut llama = Config::default().mlx;
        let p = std::env::temp_dir().join("tippi_hint_test.gguf");
        std::fs::write(&p, b"x").unwrap();
        llama.model = p.to_str().unwrap().into();
        let h_llama = install_hint(&llama);
        std::fs::remove_file(&p).ok();
        assert!(h_llama.contains("llama.cpp"), "got: {h_llama}");

        let mlx = Config::default().mlx; // default = HF repo id → MLX
        assert!(install_hint(&mlx).contains("mlx-vlm"));
    }
```

- [ ] **Step 2: 跑測試確認 fail**

Run: `cd src-tauri && cargo test --lib mlx::tests::install_hint_is_backend_aware -- --nocapture`
Expected: 編譯失敗（`install_hint` 未定義）。

- [ ] **Step 3: 實作最小程式碼**

3a. 在 `src-tauri/src/mlx.rs` 的 `build_mlx_command` **之前**新增：

```rust
/// Backend-appropriate install hint for error messages.
fn install_hint(cfg: &MlxConfig) -> &'static str {
    match cfg.backend() {
        MlxBackend::Llama => "`brew install llama.cpp`",
        MlxBackend::Mlx => "`uv tool install --python 3.12 mlx-vlm`",
    }
}
```

3b. 改 spawn 失敗訊息。`src-tauri/src/mlx.rs:67-70` 目前：

```rust
                let msg = format!(
                    "could not start mlx_lm.server: {e}\n試試看：`uv tool install --python 3.12 mlx-lm`"
                );
```

改為：

```rust
                let msg = format!(
                    "could not start inference server: {e}\n試試看：{}",
                    install_hint(cfg)
                );
```

3c. 改 process exited 訊息。`src-tauri/src/mlx.rs:109-111` 目前 `MlxStatus::Error { message: "mlx_lm.server exited; check console logs (is mlx-lm installed? `pip install mlx-lm`)".into() }`。因該處在 spawn 的 async block 內、`cfg` 不在 scope，改為不指名特定工具的泛化訊息：

```rust
                            *s = MlxStatus::Error {
                                message: "inference server exited; check console logs (llama-server / mlx server installed?)".into(),
                            };
```

3d. 改 `src-tauri/src/chat.rs:166-170`。目前：

```rust
    let MlxStatus::Ready { endpoint, model } = state.mlx.status().await else {
        return Err(
            "Tippi 還沒準備好（MLX server 沒在跑）。先檢查 `uv tool install --python 3.12 mlx-vlm`。".into(),
        );
    };
```

改為（泛化、不寫死 mlx 工具名）：

```rust
    let MlxStatus::Ready { endpoint, model } = state.mlx.status().await else {
        return Err(
            "Tippi 還沒準備好（模型 server 沒在跑）。檢查 config.toml 的 mlx.model，以及 llama-server / mlx server 是否能啟動。".into(),
        );
    };
```

- [ ] **Step 4: 跑測試確認 pass + 全測試回歸**

Run: `cd src-tauri && cargo test --lib -- --nocapture`
Expected: 全 PASS（含 config、mlx、chat 既有測試，無回歸）。

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/mlx.rs src-tauri/src/chat.rs
git commit -m "feat(mlx): backend-aware error and install hints"
```

---

### Task 4: 指向本機 Q3 GGUF + 端到端驗證（Phase 0）

**Files:**
- Modify: `~/Library/Application Support/Tippi/config.toml`（**不在 git repo 內，本任務無 code commit**）

- [ ] **Step 1: 備份既有 config（若存在）**

Run:
```bash
CFG="$HOME/Library/Application Support/Tippi/config.toml"
[ -f "$CFG" ] && cp "$CFG" "$CFG.bak.$(date +%s)" && echo "backed up" || echo "no existing config"
```
Expected: 印出 `backed up` 或 `no existing config`。

- [ ] **Step 2: 寫入指向 Q3 GGUF 的 config**

寫入 `~/Library/Application Support/Tippi/config.toml`，內容如下（`python` 與 `search.tavily_api_key` 刻意省略 — 前者用不到、後者由 `.env` 在載入時注入，見 `src-tauri/src/config.rs:124`）：

```toml
[mlx]
model = "/Users/wake/Desktop/gemma-chat/models/gguf/gemma-4-26B-A4B-it-UD-Q3_K_M.gguf"
port = 18080
host = "127.0.0.1"
auto_start = true
extra_args = []

[tippi]
name = "Tippi"
temperature = 0.7
max_tool_iterations = 4

[search]
max_results = 5
```

驗證可被解析：
```bash
cd /Users/wake/Desktop/tippi/src-tauri && cargo test --lib config:: -- --nocapture
```
Expected: config 測試全 PASS（確保 TOML 結構與 `Config` 相容）。

- [ ] **Step 3: 端到端驗證（手動）**

Run（首次 Rust 編譯 5–10 分鐘）：
```bash
cd /Users/wake/Desktop/tippi && pnpm install && pnpm tauri dev -- .
```
依序確認（手動 e2e，UI 功能正確性無法單元測試）：

1. **llama-server 起來**：另開終端
   `curl -s http://127.0.0.1:18080/v1/models | head` → 回傳含模型的 JSON（非連線拒絕）。
   或若已有外部 llama-server 在 18080，Tippi 應沿用既有 probe 直接 ready（不重複載入）。
2. **聊天串流**：app 內按 `⌘K`，輸入「你好」→ 有逐字串流回應。
3. **Tavily 工具**：問「幫我查一下今天的天氣新聞」之類需要上網的問題 →
   觀察 `web_search` 工具被呼叫且有結果（Tavily key 來自 `.env`，零設定）。
4. **狀態列**：底部 Tippi 狀態顯示 ready / 模型名稱，無 mlx 安裝錯誤紅字。

- [ ] **Step 4: 標記完成**

本任務無 repo 內檔案變更（`config.toml` 在 `~/Library`）。確認 Task 1–3 已 commit：
```bash
cd /Users/wake/Desktop/tippi && git log --oneline -4
```
Expected: 看到 Task 1–3 的三個 commit。子專案 A（Phase 0）完成，桌面版以本機 Q3 跑通。

---

## Self-Review

**Spec coverage（對照 spec 子專案 A）**
- A1 backend 自動偵測（`.gguf` 且檔案存在）→ Task 1 ✅
- A2 spawn 分支（llama-server 參數對齊參考腳本、`enriched_path`）→ Task 2 ✅
- A3 狀態/錯誤文案泛化 → Task 3 ✅
- A4 設定值套用（config.toml 指向 GGUF；Tavily 零改動）→ Task 4 Step 2 ✅
- A5 / Phase 0 驗證（llama-server 起、chat 串流、Tavily 工具）→ Task 4 Step 3 ✅
- 向後相容（非 `.gguf` 維持 MLX、預設值不改）→ Task 1 `hf_repo_id_selects_mlx_backend` 測試 + 預設 config.toml 不改 ✅

**Placeholder scan**：無 TBD/TODO；每個 code step 均含完整程式碼與確切指令、預期輸出。✅

**Type consistency**：`MlxBackend`（`Mlx`/`Llama`）在 config.rs 定義，mlx.rs 經 `use crate::config::{MlxBackend, MlxConfig}` 引用一致；`MlxConfig::backend()` 簽名一致；`llama_args(&MlxConfig) -> Vec<String>`、`install_hint(&MlxConfig) -> &'static str`、`build_llama_command`/`build_mlx_native_command`/`build_mlx_command` 全程命名一致。✅

**註記**：子專案 B（headless 網頁版 + Tailscale）為獨立計畫，另行撰寫，依賴本計畫 Phase 0 已驗證。
