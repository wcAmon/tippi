use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::State;
use crate::events::{emit as emit_event, EventSink};
use tokio::sync::{oneshot, RwLock};

use crate::checkpoints::{
    list_checkpoints_blocking, read_checkpoint_blocking, save_checkpoint_from_draft,
    CheckpointDraft,
};
use crate::delegate::{ask_claude, ask_codex, detect_all, Capabilities};
use crate::mlx::MlxStatus;
use crate::notes::search_notes_blocking;
use crate::search::tavily_search;
use crate::shell::{run_shell_command, RunShellCommandArgs};
use crate::state::AppState;
use crate::tippi::system_prompt_with_capabilities;

// ===== Public chat types =====

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolUse {
    pub name: String,
    pub arguments: Value,
    pub result: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatTurn {
    pub id: String,
    pub role: Role,
    pub content: String,
    /// Base64-encoded data URLs attached to this turn (user upload, or screenshot
    /// returned by a tool). The UI renders thumbnails; the LLM gets them via the
    /// OpenAI multimodal content-parts format.
    #[serde(default)]
    pub images: Vec<String>,
    pub tool_uses: Vec<ToolUse>,
    pub created_at: DateTime<Utc>,
    pub error: Option<String>,
}

pub struct ChatState {
    pub turns: RwLock<Vec<ChatTurn>>,
    pub session_id: RwLock<String>,
}

impl ChatState {
    pub fn new() -> Self {
        Self {
            turns: RwLock::new(Vec::new()),
            session_id: RwLock::new(uuid::Uuid::new_v4().to_string()),
        }
    }
}

pub async fn save_session(state: &AppState) {
    let turns = state.chat.turns.read().await.clone();
    let session_id = state.chat.session_id.read().await.clone();
    let path = state.sessions_dir.join(format!("{session_id}.json"));
    if let Ok(json) = serde_json::to_string_pretty(&turns) {
        let _ = tokio::fs::write(path, json).await;
    }
}

pub async fn load_latest_session(state: &AppState) {
    let Ok(entries) = std::fs::read_dir(&state.sessions_dir) else { return };
    let mut newest: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") { continue; }
        if let Ok(meta) = path.metadata() {
            if let Ok(modified) = meta.modified() {
                if newest.as_ref().map_or(true, |(t, _)| modified > *t) {
                    newest = Some((modified, path));
                }
            }
        }
    }
    if let Some((_, path)) = newest {
        if let Ok(data) = std::fs::read_to_string(&path) {
            if let Ok(turns) = serde_json::from_str::<Vec<ChatTurn>>(&data) {
                *state.chat.turns.write().await = turns;
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    *state.chat.session_id.write().await = stem.to_string();
                }
            }
        }
    }
}

// ===== OpenAI-compatible wire format =====

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
enum OAIContent {
    Text(String),
    Parts(Vec<OAIContentPart>),
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
enum OAIContentPart {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "image_url")]
    ImageUrl { image_url: ImageUrl },
}

#[derive(Debug, Clone, Serialize)]
struct ImageUrl {
    url: String,
}

#[derive(Debug, Clone, Serialize)]
struct OAIMessage {
    role: String,
    content: OAIContent,
}

impl OAIMessage {
    fn text(role: &str, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: OAIContent::Text(content.into()),
        }
    }

    fn parts(role: &str, parts: Vec<OAIContentPart>) -> Self {
        Self {
            role: role.into(),
            content: OAIContent::Parts(parts),
        }
    }
}

#[derive(Debug, Serialize)]
struct OAIRequest<'a> {
    model: &'a str,
    messages: &'a [OAIMessage],
    temperature: f32,
    max_tokens: u32,
    stream: bool,
}

#[derive(Debug, Deserialize)]
struct OAIStreamChunk {
    choices: Vec<OAIStreamChoice>,
}

#[derive(Debug, Deserialize)]
struct OAIStreamChoice {
    #[serde(default)]
    delta: OAIStreamDelta,
}

#[derive(Debug, Default, Deserialize)]
struct OAIStreamDelta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
struct ChatDeltaEvent<'a> {
    turn_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    delta: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<&'a str>,
    done: bool,
}

// ===== Commands =====

#[derive(Debug, Deserialize)]
pub struct ChatSendArgs {
    pub message: String,
    /// Optional context the UI attached (e.g., highlighted terminal text).
    pub context: Option<String>,
    /// Optional list of base64 data URLs (e.g. `data:image/png;base64,...`).
    #[serde(default)]
    pub images: Vec<String>,
}

pub async fn chat_send_inner(
    state: &Arc<AppState>,
    args: ChatSendArgs,
) -> Result<ChatTurn, String> {
    let MlxStatus::Ready { endpoint, model } = state.mlx.status().await else {
        return Err(
            "Tippi 還沒準備好（模型 server 沒在跑）。檢查 config.toml 的 mlx.model，以及 llama-server / mlx server 是否能啟動。".into(),
        );
    };

    let cfg = state.config.read().await.clone();
    let caps = state.capabilities.read().await.clone();
    let sink = state.events().await;
    let memory = tokio::fs::read_to_string(&state.memory_path).await.unwrap_or_default();

    let user_turn = ChatTurn {
        id: uuid::Uuid::new_v4().to_string(),
        role: Role::User,
        content: args.message.clone(),
        images: args.images.clone(),
        tool_uses: vec![],
        created_at: Utc::now(),
        error: None,
    };
    state.chat.turns.write().await.push(user_turn.clone());
    emit_event(sink.as_ref(), "chat-turn", &user_turn);

    let mut messages = build_messages(
        state.chat.turns.read().await.as_slice(),
        &args.context,
        &caps,
        &memory,
    );

    let mut tool_uses: Vec<ToolUse> = Vec::new();
    let mut final_text = String::new();
    let mut last_reasoning = String::new();
    let mut error: Option<String> = None;
    let assistant_id = uuid::Uuid::new_v4().to_string();
    let mut stream_started = false;

    for iter in 0..cfg.tippi.max_tool_iterations {
        let mut held = String::new();
        let mut suppress_stream = false;
        let stream_result = call_llm_stream(
            &state.http,
            &endpoint,
            &model,
            &messages,
            cfg.tippi.temperature,
            cfg.tippi.max_tokens,
            |delta| {
                if suppress_stream {
                    return;
                }
                if !stream_started {
                    held.push_str(delta);
                    let trimmed = held.trim_start();
                    if looks_like_pending_tool_call(trimmed) {
                        suppress_stream = true;
                        return;
                    }
                    emit_stream_start(sink.as_ref(), &assistant_id, &mut stream_started);
                    if !held.is_empty() {
                        emit_event(
                            sink.as_ref(),
                            "chat-delta",
                            ChatDeltaEvent {
                                turn_id: &assistant_id,
                                delta: Some(held.as_str()),
                                content: None,
                                done: false,
                            },
                        );
                        held.clear();
                    }
                    return;
                }
                emit_event(
                    sink.as_ref(),
                    "chat-delta",
                    ChatDeltaEvent {
                        turn_id: &assistant_id,
                        delta: Some(delta),
                        content: None,
                        done: false,
                    },
                );
            },
        )
        .await;
        match stream_result {
            Ok(out) => {
                let LlmOut { content: text, reasoning } = out;
                if let Some((tc, surrounding)) = extract_tool_call(&text) {
                    if stream_started {
                        let notice = "（Tippi 正在用工具看看…）";
                        emit_event(
                            sink.as_ref(),
                            "chat-delta",
                            ChatDeltaEvent {
                                turn_id: &assistant_id,
                                delta: None,
                                content: Some(notice),
                                done: false,
                            },
                        );
                    }
                    messages.push(OAIMessage::text(
                        "assistant",
                        format!("{surrounding}\n<tool_call>{}</tool_call>", tc.raw),
                    ));

                    let (result_json, image_data_url) = run_tool(state, sink.as_ref(), &tc).await;
                    let result_text =
                        serde_json::to_string(&result_json).unwrap_or_else(|_| "{}".into());

                    // If the tool produced an image (screenshot, etc.), wrap the
                    // user message as a multimodal payload so the VLM actually
                    // sees the picture; otherwise plain text is enough.
                    let tool_msg = if let Some(url) = image_data_url.as_ref() {
                        OAIMessage::parts(
                            "user",
                            vec![
                                OAIContentPart::Text {
                                    text: format!("<tool_result>{result_text}</tool_result>"),
                                },
                                OAIContentPart::ImageUrl {
                                    image_url: ImageUrl { url: url.clone() },
                                },
                            ],
                        )
                    } else {
                        OAIMessage::text(
                            "user",
                            format!("<tool_result>{result_text}</tool_result>"),
                        )
                    };
                    messages.push(tool_msg);

                    tool_uses.push(ToolUse {
                        name: tc.name.clone(),
                        arguments: tc.arguments.clone(),
                        result: result_json,
                    });

                    emit_event(
                        sink.as_ref(),
                        "chat-tool",
                        json!({"name": tc.name, "arguments": tc.arguments}),
                    );
                    continue;
                }
                final_text = text.trim().to_string();
                last_reasoning = reasoning;
                break;
            }
            Err(e) => {
                let msg = e.to_string();
                if iter == 0 {
                    error = Some(msg.clone());
                    final_text = format!("（嗚哇～Tippi 暫時連不上腦袋…{msg}）");
                } else {
                    final_text = format!("（Tippi 在用工具的時候出了一點問題：{msg}）");
                }
                break;
            }
        }
    }

    if final_text.is_empty() && error.is_none() {
        let r = last_reasoning.trim();
        if !r.is_empty() {
            final_text = r.to_string();
        } else {
            final_text = "（Tippi 想了一下還是不確定要怎麼回答…可以再說一次嗎？）".into();
        }
    }

    let assistant_turn = ChatTurn {
        id: assistant_id.clone(),
        role: Role::Assistant,
        content: final_text,
        images: vec![],
        tool_uses,
        created_at: Utc::now(),
        error,
    };
    state.chat.turns.write().await.push(assistant_turn.clone());
    emit_event(sink.as_ref(), "chat-turn", &assistant_turn);
    if stream_started {
        emit_event(
            sink.as_ref(),
            "chat-delta",
            ChatDeltaEvent {
                turn_id: &assistant_id,
                delta: None,
                content: None,
                done: true,
            },
        );
    }

    save_session(state).await;

    Ok(assistant_turn)
}

#[tauri::command]
pub async fn chat_send(
    state: State<'_, Arc<AppState>>,
    args: ChatSendArgs,
) -> Result<ChatTurn, String> {
    chat_send_inner(&state, args).await
}

fn emit_stream_start(sink: &dyn EventSink, turn_id: &str, stream_started: &mut bool) {
    if *stream_started {
        return;
    }
    let streaming_turn = ChatTurn {
        id: turn_id.to_string(),
        role: Role::Assistant,
        content: String::new(),
        images: vec![],
        tool_uses: vec![],
        created_at: Utc::now(),
        error: None,
    };
    emit_event(sink, "chat-turn", &streaming_turn);
    *stream_started = true;
}

#[tauri::command]
pub async fn chat_history(state: State<'_, Arc<AppState>>) -> Result<Vec<ChatTurn>, String> {
    Ok(state.chat.turns.read().await.clone())
}

#[tauri::command]
pub async fn chat_clear(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    *state.chat.session_id.write().await = uuid::Uuid::new_v4().to_string();
    state.chat.turns.write().await.clear();
    save_session(&state).await;
    Ok(())
}

#[tauri::command]
pub async fn mlx_status(state: State<'_, Arc<AppState>>) -> Result<MlxStatus, String> {
    Ok(state.mlx.status().await)
}

#[tauri::command]
pub async fn capabilities_get(state: State<'_, Arc<AppState>>) -> Result<Capabilities, String> {
    Ok(state.capabilities.read().await.clone())
}

#[tauri::command]
pub async fn capabilities_refresh(
    state: State<'_, Arc<AppState>>,
) -> Result<Capabilities, String> {
    let caps = detect_all().await;
    *state.capabilities.write().await = caps.clone();
    Ok(caps)
}

#[derive(Debug, Deserialize)]
pub struct ScreenshotResponseArgs {
    pub request_id: String,
    /// Either `image` (base64 data URL) or `error` must be set.
    pub image: Option<String>,
    pub error: Option<String>,
}

pub async fn screenshot_response_inner(
    state: &Arc<AppState>,
    args: ScreenshotResponseArgs,
) -> Result<(), String> {
    let mut waiters = state.screenshot_waiters.lock().await;
    if let Some(tx) = waiters.remove(&args.request_id) {
        let result = match (args.image, args.error) {
            (Some(img), _) => Ok(img),
            (None, Some(err)) => Err(err),
            (None, None) => Err("screenshot returned neither image nor error".into()),
        };
        let _ = tx.send(result);
    }
    Ok(())
}

#[tauri::command]
pub async fn screenshot_response(
    state: State<'_, Arc<AppState>>,
    args: ScreenshotResponseArgs,
) -> Result<(), String> {
    screenshot_response_inner(&state, args).await
}

// ===== Helpers =====

fn build_messages(
    history: &[ChatTurn],
    context: &Option<String>,
    capabilities: &Capabilities,
    memory: &str,
) -> Vec<OAIMessage> {
    let mut out = Vec::new();
    out.push(OAIMessage::text("system", system_prompt_with_capabilities(capabilities, memory)));
    if let Some(ctx) = context {
        if !ctx.trim().is_empty() {
            out.push(OAIMessage::text("user", format!("【附帶 context】\n{}", ctx)));
        }
    }
    let window_start = history.len().saturating_sub(20);
    for turn in &history[window_start..] {
        match turn.role {
            Role::User => {
                if turn.images.is_empty() {
                    out.push(OAIMessage::text("user", turn.content.clone()));
                } else {
                    let mut parts: Vec<OAIContentPart> = Vec::new();
                    if !turn.content.is_empty() {
                        parts.push(OAIContentPart::Text { text: turn.content.clone() });
                    }
                    for url in &turn.images {
                        parts.push(OAIContentPart::ImageUrl {
                            image_url: ImageUrl { url: url.clone() },
                        });
                    }
                    out.push(OAIMessage::parts("user", parts));
                }
            }
            Role::Assistant => {
                out.push(OAIMessage::text("assistant", turn.content.clone()));
            }
            Role::System => {}
        }
    }
    out
}

struct LlmOut {
    content: String,
    reasoning: String,
}

async fn call_llm_stream(
    http: &reqwest::Client,
    endpoint: &str,
    model: &str,
    messages: &[OAIMessage],
    temperature: f32,
    max_tokens: u32,
    mut on_delta: impl FnMut(&str),
) -> anyhow::Result<LlmOut> {
    let body = OAIRequest {
        model,
        messages,
        temperature,
        max_tokens,
        stream: true,
    };
    let resp = http
        .post(format!("{endpoint}/v1/chat/completions"))
        .json(&body)
        .send()
        .await?
        .error_for_status()?;
    let mut stream = resp.bytes_stream();
    let mut pending = String::new();
    let mut content_out = String::new();
    let mut reasoning_out = String::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        pending.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(idx) = pending.find('\n') {
            let line = pending[..idx].trim_end_matches('\r').to_string();
            pending = pending[idx + 1..].to_string();
            if let Some(piece) = parse_stream_line(&line)? {
                if let Some(c) = piece.content.as_deref() {
                    on_delta(c);
                    content_out.push_str(c);
                }
                if let Some(r) = piece.reasoning.as_deref() {
                    reasoning_out.push_str(r);
                }
            }
        }
    }
    if !pending.trim().is_empty() {
        if let Some(piece) = parse_stream_line(pending.trim_end_matches('\r'))? {
            if let Some(c) = piece.content.as_deref() {
                on_delta(c);
                content_out.push_str(c);
            }
            if let Some(r) = piece.reasoning.as_deref() {
                reasoning_out.push_str(r);
            }
        }
    }
    Ok(LlmOut {
        content: content_out,
        reasoning: reasoning_out,
    })
}

/// One streamed delta: visible answer text and/or hidden reasoning text.
/// Reasoning models emit `reasoning_content` before/instead of `content`.
#[derive(Debug, Default, PartialEq)]
struct StreamDelta {
    content: Option<String>,
    reasoning: Option<String>,
}

fn parse_stream_line(line: &str) -> anyhow::Result<Option<StreamDelta>> {
    let line = line.trim();
    if line.is_empty() || line.starts_with(':') {
        return Ok(None);
    }
    let Some(data) = line.strip_prefix("data:") else {
        return Ok(None);
    };
    let data = data.trim();
    if data == "[DONE]" {
        return Ok(None);
    }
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
}

fn looks_like_pending_tool_call(trimmed_prefix: &str) -> bool {
    !trimmed_prefix.is_empty()
        && ("<tool_call>".starts_with(trimmed_prefix)
            || trimmed_prefix.starts_with("<tool_call"))
}

#[derive(Debug, Clone)]
struct ParsedToolCall {
    name: String,
    arguments: Value,
    raw: String,
}

fn extract_tool_call(text: &str) -> Option<(ParsedToolCall, String)> {
    let start_tag = "<tool_call>";
    let end_tag = "</tool_call>";
    let start = text.find(start_tag)?;
    let after = start + start_tag.len();
    let end = text[after..].find(end_tag)?;
    let inner = text[after..after + end].trim();
    let surrounding = text[..start].trim().to_string();
    let value: Value = serde_json::from_str(inner).ok()?;
    let name = value.get("name")?.as_str()?.to_string();
    let arguments = value
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    Some((
        ParsedToolCall {
            name,
            arguments,
            raw: inner.to_string(),
        },
        surrounding,
    ))
}

/// Execute one tool call. Returns `(result_json, optional_image_data_url)`.
/// The image is only set by visual tools (screenshot_terminal). When present,
/// the caller wraps the upcoming tool_result message as multimodal content so
/// the VLM literally sees the picture.
async fn run_tool(
    state: &Arc<AppState>,
    sink: &dyn EventSink,
    call: &ParsedToolCall,
) -> (Value, Option<String>) {
    match call.name.as_str() {
        "list_sessions" => {
            let sessions = state.pty.list().await;
            (json!({"sessions": sessions}), None)
        }
        "peek_terminal" => {
            let session_id = call
                .arguments
                .get("session_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            let max_bytes = call
                .arguments
                .get("max_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(2000) as usize;
            let value = match state.pty.peek(session_id, max_bytes).await {
                Some(text) => json!({"session_id": session_id, "tail": text}),
                None => json!({"error": format!("no session {session_id}")}),
            };
            (value, None)
        }
        "screenshot_terminal" => {
            let session_id = call
                .arguments
                .get("session_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let request_id = uuid::Uuid::new_v4().to_string();
            let (tx, rx) = oneshot::channel::<Result<String, String>>();
            state
                .screenshot_waiters
                .lock()
                .await
                .insert(request_id.clone(), tx);

            emit_event(
                sink,
                "screenshot-request",
                json!({"request_id": request_id, "session_id": session_id}),
            );

            match tokio::time::timeout(Duration::from_secs(8), rx).await {
                Ok(Ok(Ok(data_url))) => (
                    json!({
                        "ok": true,
                        "session_id": session_id,
                        "note": "screenshot captured; image attached to this tool_result"
                    }),
                    Some(data_url),
                ),
                Ok(Ok(Err(msg))) => (json!({"error": msg}), None),
                Ok(Err(_)) => (json!({"error": "screenshot channel closed"}), None),
                Err(_) => {
                    state.screenshot_waiters.lock().await.remove(&request_id);
                    (json!({"error": "screenshot timed out after 8s"}), None)
                }
            }
        }
        "run_shell_command" => {
            let command = call
                .arguments
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let cwd = call
                .arguments
                .get("cwd")
                .and_then(Value::as_str)
                .map(str::to_string);
            let timeout_secs = call
                .arguments
                .get("timeout_secs")
                .and_then(Value::as_u64);
            let allow_unsafe = call
                .arguments
                .get("allow_unsafe")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let value = match run_shell_command(RunShellCommandArgs {
                command,
                cwd,
                timeout_secs,
                allow_unsafe,
            })
            .await
            {
                Ok(result) => serde_json::to_value(result).unwrap_or(json!({})),
                Err(e) => json!({"error": e}),
            };
            (value, None)
        }
        "send_to_terminal" => {
            let session_id = call
                .arguments
                .get("session_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut text = call
                .arguments
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let press_enter = call
                .arguments
                .get("press_enter")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if press_enter && !text.ends_with('\n') {
                text.push('\n');
            }
            let value = match state.pty.write_text(&session_id, text).await {
                Ok(()) => json!({"ok": true, "session_id": session_id}),
                Err(e) => json!({"error": e}),
            };
            (value, None)
        }
        "save_note" => {
            let title = call
                .arguments
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Untitled")
                .to_string();
            let content = call
                .arguments
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let dir = state.notes_dir.clone();
            let id = uuid::Uuid::new_v4().to_string();
            let path = dir.join(format!("{id}.md"));
            let payload = format!("# {title}\n\n{content}\n");
            let value = match std::fs::write(&path, payload) {
                Ok(_) => json!({"ok": true, "id": id, "title": title}),
                Err(e) => json!({"error": format!("write failed: {e}")}),
            };
            (value, None)
        }
        "list_notes" => {
            let dir = state.notes_dir.clone();
            let notes = tokio::task::spawn_blocking(move || search_notes_blocking(&dir, "", 20))
                .await
                .unwrap_or_default();
            (json!({"notes": notes}), None)
        }
        "search_notes" => {
            let query = call
                .arguments
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let dir = state.notes_dir.clone();
            let q = query.clone();
            let notes = tokio::task::spawn_blocking(move || search_notes_blocking(&dir, &q, 10))
                .await
                .unwrap_or_default();
            (json!({"query": query, "notes": notes}), None)
        }
        "save_session_checkpoint" => {
            let session_id = call
                .arguments
                .get("session_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            let title = call
                .arguments
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_string);
            let goal = call
                .arguments
                .get("goal")
                .and_then(Value::as_str)
                .map(str::to_string);
            let summary = call
                .arguments
                .get("summary")
                .and_then(Value::as_str)
                .map(str::to_string);
            let next_step = call
                .arguments
                .get("next_step")
                .and_then(Value::as_str)
                .map(str::to_string);
            let max_bytes = call
                .arguments
                .get("max_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(12 * 1024) as usize;
            let value = match state.pty.snapshot(session_id, max_bytes).await {
                Some(snapshot) => {
                    let draft = CheckpointDraft {
                        session_id: snapshot.id,
                        title: title.or_else(|| Some(snapshot.title)),
                        cwd: snapshot.cwd,
                        command_line: snapshot.command_line,
                        command_kind: snapshot.command_kind,
                        goal,
                        summary,
                        next_step,
                        terminal_tail: snapshot.terminal_tail,
                    };
                    match save_checkpoint_from_draft(state.checkpoints_dir.clone(), draft).await {
                        Ok(saved) => serde_json::to_value(saved).unwrap_or(json!({})),
                        Err(e) => json!({"error": format!("checkpoint save failed: {e}")}),
                    }
                }
                None => json!({"error": format!("no session {session_id}")}),
            };
            (value, None)
        }
        "list_checkpoints" => {
            let dir = state.checkpoints_dir.clone();
            let checkpoints =
                tokio::task::spawn_blocking(move || list_checkpoints_blocking(&dir))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()));
            match checkpoints {
                Ok(items) => (json!({"checkpoints": items}), None),
                Err(e) => (json!({"error": e}), None),
            }
        }
        "read_checkpoint" => {
            let id = call
                .arguments
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let path = state.checkpoints_dir.join(format!("{}.md", sanitize_tool_id(&id)));
            let checkpoint =
                tokio::task::spawn_blocking(move || read_checkpoint_blocking(&path, &id))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()));
            match checkpoint {
                Ok(item) => (serde_json::to_value(item).unwrap_or(json!({})), None),
                Err(e) => (json!({"error": e}), None),
            }
        }
        "web_search" => {
            let query = call
                .arguments
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let cfg = state.config.read().await.clone();
            let max = call
                .arguments
                .get("max_results")
                .and_then(Value::as_u64)
                .unwrap_or(cfg.search.max_results as u64) as u8;
            let Some(key) = cfg.search.tavily_api_key.clone() else {
                return (
                    json!({
                        "error": "Tavily API key 沒設定 — 設環境變數 TAVILY_API_KEY 或在 config 填一下。"
                    }),
                    None,
                );
            };
            let value = match tavily_search(&state.http, &key, &query, max).await {
                Ok(out) => serde_json::to_value(out).unwrap_or(json!({})),
                Err(e) => json!({"error": format!("search failed: {e}")}),
            };
            (value, None)
        }
        "list_capabilities" => {
            let caps = state.capabilities.read().await.clone();
            (serde_json::to_value(caps).unwrap_or(json!({})), None)
        }
        "ask_claude" => {
            let prompt = call
                .arguments
                .get("prompt")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let secs = call
                .arguments
                .get("timeout_secs")
                .and_then(Value::as_u64)
                .unwrap_or(180);
            let caps = state.capabilities.read().await.clone();
            if !caps.claude.installed {
                return (
                    json!({
                        "error": "claude CLI 沒安裝。pnpm add -g @anthropic-ai/claude-code"
                    }),
                    None,
                );
            }
            let value = match ask_claude(&prompt, secs).await {
                Ok(out) => json!({"ok": true, "stdout": out}),
                Err(e) => json!({"error": e}),
            };
            (value, None)
        }
        "ask_codex" => {
            let prompt = call
                .arguments
                .get("prompt")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let secs = call
                .arguments
                .get("timeout_secs")
                .and_then(Value::as_u64)
                .unwrap_or(180);
            let caps = state.capabilities.read().await.clone();
            if !caps.codex.installed {
                return (
                    json!({"error": "codex CLI 沒安裝。pnpm add -g @openai/codex"}),
                    None,
                );
            }
            let value = match ask_codex(&prompt, secs).await {
                Ok(out) => json!({"ok": true, "stdout": out}),
                Err(e) => json!({"error": e}),
            };
            (value, None)
        }
        "update_memory" => {
            let content = call
                .arguments
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if content.trim().is_empty() {
                return (json!({"error": "content is empty"}), None);
            }
            let mut existing = tokio::fs::read_to_string(&state.memory_path)
                .await
                .unwrap_or_default();
            if !existing.is_empty() && !existing.ends_with('\n') {
                existing.push('\n');
            }
            existing.push_str(&format!("- {}\n", content.trim()));
            let value = match tokio::fs::write(&state.memory_path, &existing).await {
                Ok(_) => json!({"ok": true, "note": "已存入記憶"}),
                Err(e) => json!({"error": format!("write failed: {e}")}),
            };
            (value, None)
        }
        _ => (json!({"error": format!("unknown tool: {}", call.name)}), None),
    }
}

fn sanitize_tool_id(id: &str) -> String {
    id.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn blank_stream_prefix_does_not_suppress_normal_streaming() {
        assert!(!looks_like_pending_tool_call(""));
        assert!(!looks_like_pending_tool_call("   ".trim_start()));
    }

    #[test]
    fn tool_call_prefix_suppresses_streaming_until_tool_is_parsed() {
        assert!(looks_like_pending_tool_call("<"));
        assert!(looks_like_pending_tool_call("<tool_call"));
        assert!(looks_like_pending_tool_call("<tool_call>{"));
        assert!(!looks_like_pending_tool_call("嗨"));
    }

}
