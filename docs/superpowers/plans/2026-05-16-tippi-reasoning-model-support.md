# Tippi Follow-up：reasoning 模型支援 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Steps use checkbox (`- [ ]`) syntax.

**Goal:** 讓 Tippi 的聊天在 reasoning-heavy 模型（如使用者的 `gemma-4-26B-A4B-it-UD-Q3_K_M.gguf`）下正常運作，不再因為推理 token 吃光預算、`content` 為空而顯示誤導的罐頭「想不出來」訊息。

**Architecture:** 兩個來源造成 bug：(1) `OAIRequest.max_tokens` 寫死 2048，reasoning 模型推理就用光；(2) `OAIStreamDelta` 只解析 `content`、丟棄 `reasoning_content`，`content` 空時 Tippi 顯示罐頭訊息。修法：max_tokens 變成可設定（預設拉高）、解析並累積 `reasoning_content`、當最終 `content` 為空但有 `reasoning` 時改用 reasoning 當回覆。

**Tech Stack:** Rust（`src-tauri/`）、`cargo test`、前端 TS 型別（`src/api/tauri.ts`）。

**根因驗證**：用 Tippi 確切 streaming wire 路徑重現 —— 邏輯謎題 @ max_tokens=2048 得到 `content` 0 字、`reasoning_content` 5959 字、finish_reason `length`；max_tokens=8192 則 `content` 1960 字、finish_reason `stop`。單拉 max_tokens 是 OK 繃，需同時處理 reasoning_content。

---

## File Structure

| 檔案 | 責任 | 變更 |
|---|---|---|
| `src-tauri/src/config.rs` | 設定結構 | `TippiConfig` 加 `max_tokens`（serde default 4096）+ `Default` + 測試 |
| `src/api/tauri.ts` | 前端 Config 型別 | `tippi` 介面加 `max_tokens: number` |
| `src-tauri/src/chat.rs` | 聊天串流解析與組裝 | `OAIStreamDelta` 加 `reasoning_content`；`parse_stream_line` 回傳 `StreamDelta`；`call_llm_stream` 分別累積 content/reasoning 並回傳結構；`chat_send` 用 cfg max_tokens、content 空時以 reasoning 取代罐頭；更新既有測試 + 新測試 |

---

### Task A: max_tokens 可設定

**Files:**
- Modify: `src-tauri/src/config.rs`（`TippiConfig` struct ~30-35；`Default` ~54-58；測試加進既有 `mod tests`）
- Modify: `src/api/tauri.ts`（`Config` 介面的 `tippi` ~114）

- [ ] **Step 1: 寫失敗測試** — 在 `src-tauri/src/config.rs` 既有 `mod tests` 內新增：

```rust
    #[test]
    fn tippi_config_has_default_max_tokens() {
        let c = Config::default();
        assert_eq!(c.tippi.max_tokens, 4096);
    }

    #[test]
    fn tippi_config_max_tokens_defaults_when_absent_in_toml() {
        // 舊的 config.toml（沒有 max_tokens 欄位）仍應解析成功並套用預設
        let toml = r#"
[mlx]
model = "x"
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
"#;
        let cfg: Config = toml::from_str(toml).expect("parse");
        assert_eq!(cfg.tippi.max_tokens, 4096);
    }
```

- [ ] **Step 2: 跑測試確認 fail** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib config:: -- --nocapture`。Expected：編譯失敗（`max_tokens` 欄位不存在）。

- [ ] **Step 3: 實作**

3a. `src-tauri/src/config.rs` `TippiConfig`（約 `src-tauri/src/config.rs:30-35`）目前：
```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TippiConfig {
    pub name: String,
    pub temperature: f32,
    pub max_tool_iterations: u8,
}
```
改為（加 `max_tokens` 欄位 + serde default 讓舊 config/前端 payload 無此欄位仍可解析）：
```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TippiConfig {
    pub name: String,
    pub temperature: f32,
    pub max_tool_iterations: u8,
    /// Upper bound on tokens per LLM turn. Reasoning models spend tokens on
    /// hidden reasoning before the visible answer, so this must be generous.
    #[serde(default = "default_max_tokens")]
    pub max_tokens: u32,
}

fn default_max_tokens() -> u32 {
    4096
}
```

3b. `Default for Config`（約 `src-tauri/src/config.rs:54-58`）的 `TippiConfig { ... }` 目前：
```rust
            tippi: TippiConfig {
                name: "Tippi".into(),
                temperature: 0.7,
                max_tool_iterations: 4,
            },
```
改為：
```rust
            tippi: TippiConfig {
                name: "Tippi".into(),
                temperature: 0.7,
                max_tool_iterations: 4,
                max_tokens: default_max_tokens(),
            },
```

3c. `src/api/tauri.ts` 的 `Config` 介面（約 `src/api/tauri.ts:114`）目前：
```ts
  tippi: { name: string; temperature: number; max_tool_iterations: number };
```
改為：
```ts
  tippi: { name: string; temperature: number; max_tool_iterations: number; max_tokens: number };
```

- [ ] **Step 4: 跑測試確認 pass** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib config:: -- --nocapture`。Expected：PASS（含兩個新測試與既有 config/dotenv 測試）。並 `cargo build --lib` 成功。

- [ ] **Step 5: Commit**
```bash
git add src-tauri/src/config.rs src/api/tauri.ts
git commit -m "feat(config): configurable chat max_tokens (default 4096)"
```

---

### Task B: chat.rs reasoning_content 處理

**Files:**
- Modify: `src-tauri/src/chat.rs`（`OAIStreamDelta` ~132-136；`parse_stream_line` ~509-527；`call_llm_stream` ~464-507；`chat_send` 串流結果處理 ~246-323；既有測試 ~917-926）

- [ ] **Step 1: 寫失敗測試** — 在 `src-tauri/src/chat.rs` 既有 `mod tests` 內，**取代**既有的 `parses_openai_stream_content_delta` 與 `ignores_openai_stream_done_line` 兩個測試，並新增 reasoning 測試（最終為下列三個）：

```rust
    #[test]
    fn parses_openai_stream_content_delta() {
        let line = r#"data: {"choices":[{"delta":{"content":"嗨"}}]}"#;
        assert_eq!(
            parse_stream_line(line).unwrap(),
            Some(StreamDelta { content: Some("嗨".into()), reasoning: None })
        );
    }

    #[test]
    fn parses_openai_stream_reasoning_delta() {
        let line = r#"data: {"choices":[{"delta":{"reasoning_content":"想一下"}}]}"#;
        assert_eq!(
            parse_stream_line(line).unwrap(),
            Some(StreamDelta { content: None, reasoning: Some("想一下".into()) })
        );
    }

    #[test]
    fn ignores_openai_stream_done_line() {
        assert_eq!(parse_stream_line("data: [DONE]").unwrap(), None);
    }
```

- [ ] **Step 2: 跑測試確認 fail** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib chat:: -- --nocapture`。Expected：編譯失敗（`StreamDelta` 未定義、`parse_stream_line` 回傳型別不符）。

- [ ] **Step 3: 實作**

3a. `OAIStreamDelta`（約 `src-tauri/src/chat.rs:132-136`）目前：
```rust
#[derive(Debug, Default, Deserialize)]
struct OAIStreamDelta {
    #[serde(default)]
    content: Option<String>,
}
```
改為（加 `reasoning_content`，相容無此欄位的回應）：
```rust
#[derive(Debug, Default, Deserialize)]
struct OAIStreamDelta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
}
```

3b. 在 `parse_stream_line` 之前新增可測試的 `StreamDelta`：
```rust
/// One streamed delta: visible answer text and/or hidden reasoning text.
/// Reasoning models emit `reasoning_content` before/instead of `content`.
#[derive(Debug, Default, PartialEq)]
struct StreamDelta {
    content: Option<String>,
    reasoning: Option<String>,
}
```

3c. `parse_stream_line`（約 `src-tauri/src/chat.rs:509-527`）目前簽名 `fn parse_stream_line(line: &str) -> anyhow::Result<Option<String>>`，最後是：
```rust
    let chunk: OAIStreamChunk = serde_json::from_str(data)?;
    Ok(chunk
        .choices
        .into_iter()
        .next()
        .and_then(|c| c.delta.content))
```
改為回傳 `StreamDelta`（保留前面 `[DONE]`/空行回 `Ok(None)` 的邏輯不動，只改尾段與簽名）：
```rust
fn parse_stream_line(line: &str) -> anyhow::Result<Option<StreamDelta>> {
```
尾段改為：
```rust
    let chunk: OAIStreamChunk = serde_json::from_str(data)?;
    let Some(choice) = chunk.choices.into_iter().next() else {
        return Ok(None);
    };
    let content = choice.delta.content.filter(|s| !s.is_empty());
    let reasoning = choice.delta.reasoning_content.filter(|s| !s.is_empty());
    if content.is_none() && reasoning.is_none() {
        return Ok(None);
    }
    Ok(Some(StreamDelta { content, reasoning }))
```

3d. `call_llm_stream`（約 `src-tauri/src/chat.rs:464-507`）：
- 請求 body 的 `max_tokens: 2048` 改為由參數帶入。將函式簽名加一個參數 `max_tokens: u32`：把
  `mut on_delta: impl FnMut(&str),` 之前加上 `max_tokens: u32,`，並把 body 的 `max_tokens: 2048,` 改為 `max_tokens,`。
- 回傳型別由 `anyhow::Result<String>` 改為 `anyhow::Result<LlmOut>`，其中在檔案內（`call_llm_stream` 之前）新增：
```rust
struct LlmOut {
    content: String,
    reasoning: String,
}
```
- 內部累積：把原本單一 `let mut out = String::new();` 改為：
```rust
    let mut content_out = String::new();
    let mut reasoning_out = String::new();
```
  把兩處 `if let Some(delta) = parse_stream_line(...)? { on_delta(&delta); out.push_str(&delta); }`
  改為（只串流可見 content，reasoning 僅累積不串流）：
```rust
        if let Some(piece) = parse_stream_line(&line)? {
            if let Some(c) = piece.content.as_deref() {
                on_delta(c);
                content_out.push_str(c);
            }
            if let Some(r) = piece.reasoning.as_deref() {
                reasoning_out.push_str(r);
            }
        }
```
  （流末殘餘那段 `if !pending.trim().is_empty()` 同樣改用 piece 解析；維持原本「解析失敗則略過」的行為。）
  函式結尾 `Ok(out)` 改為 `Ok(LlmOut { content: content_out, reasoning: reasoning_out })`。

3e. `chat_send` 呼叫端（約 `src-tauri/src/chat.rs:202` 起的 `call_llm_stream(...)` 與 `match stream_result`）：
- 呼叫加入 max_tokens 參數：在 `&messages,` 與 `cfg.tippi.temperature,` 之後（對齊 `call_llm_stream` 新簽名）傳入 `cfg.tippi.max_tokens`。具體：原呼叫 `call_llm_stream(&state.http, &endpoint, &model, &messages, cfg.tippi.temperature, |delta| { ... })` 改為 `call_llm_stream(&state.http, &endpoint, &model, &messages, cfg.tippi.temperature, cfg.tippi.max_tokens, |delta| { ... })`。
- `match stream_result { Ok(text) => { ... } }`：原本 `text` 是 `String`，現在是 `LlmOut`。將分支改為先綁定 `let LlmOut { content: text, reasoning } = out;`（把 `Ok(text)` 改成 `Ok(out)` 並在區塊首行解構），其餘使用 `text` 之處（`extract_tool_call(&text)`、`final_text = text.trim().to_string()`）不變；把該輪的 `reasoning` 保存到迴圈外一個 `let mut last_reasoning = String::new();`（在迴圈前宣告），於成功且非 tool_call 分支設定 `last_reasoning = reasoning;`。
- 空回覆 fallback（約 `src-tauri/src/chat.rs:321-323`）目前：
```rust
    if final_text.is_empty() && error.is_none() {
        final_text = "（Tippi 想了一下還是不確定要怎麼回答…可以再說一次嗎？）".into();
    }
```
改為（content 空但有 reasoning 時，改用 reasoning，而非誤導罐頭）：
```rust
    if final_text.is_empty() && error.is_none() {
        let r = last_reasoning.trim();
        if !r.is_empty() {
            final_text = r.to_string();
        } else {
            final_text = "（Tippi 想了一下還是不確定要怎麼回答…可以再說一次嗎？）".into();
        }
    }
```

- [ ] **Step 4: 跑測試確認 pass + 全回歸** — `cd src-tauri && export PATH="$HOME/.cargo/bin:$PATH" && cargo test --lib -- --nocapture`。Expected：全 PASS（chat 的三個串流測試 + `looks_like_pending_tool_call`/tool_call 既有測試 + config/mlx/pty 等，無回歸）。並 `cargo build --lib` 成功。

- [ ] **Step 5: Commit**
```bash
git add src-tauri/src/chat.rs
git commit -m "feat(chat): parse reasoning_content and use it when content is empty"
```

---

## Self-Review

**Spec coverage**
- max_tokens 寫死 → 可設定（serde default 4096，舊 config/前端相容）→ Task A ✅
- 前端 Config 型別同步 → Task A 3c ✅
- `reasoning_content` 被丟棄 → 解析並累積 → Task B 3a/3c/3d ✅
- content 空但有 reasoning → 顯示 reasoning 而非罐頭 → Task B 3e ✅
- 既有串流測試需配合新型別更新、新增 reasoning 測試 → Task B Step 1 ✅
- 全回歸（tool_call 抑制等不受影響：只串流 content，與原行為一致）→ Task B Step 4 ✅

**Placeholder scan**：無 TBD；每步含完整程式碼與確切指令/預期。✅

**Type consistency**：`StreamDelta { content: Option<String>, reasoning: Option<String> }`、`LlmOut { content: String, reasoning: String }`、`parse_stream_line -> Result<Option<StreamDelta>>`、`call_llm_stream(..., max_tokens: u32, on_delta) -> Result<LlmOut>`、`TippiConfig.max_tokens: u32` / `default_max_tokens()` 全程一致。`chat_send` 解構 `LlmOut { content: text, reasoning }` 後沿用既有 `text` 變數名，最小化既有程式碼擾動。✅

**範圍**：僅修 reasoning 模型可用性根因，不動 UI 元件、不改桌面版其他行為、不碰子專案 B（網頁版）。
