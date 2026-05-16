use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};

use base64::Engine;
use chrono::{DateTime, Utc};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use tauri::State;
use crate::events::{emit as emit_event, EventSink};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::state::AppState;

/// Roughly 5000 lines of typical output (≈200KB). When Tippi peeks the terminal
/// we render the tail of this buffer; the ring forgets older data automatically.
const RING_CAPACITY: usize = 200 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandKind {
    Bash,
    Ssh,
    Claude,
    Codex,
    Custom,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub command_line: String,
    pub command_kind: CommandKind,
    pub created_at: DateTime<Utc>,
    pub last_activity_at: DateTime<Utc>,
    pub rows: u16,
    pub cols: u16,
    pub alive: bool,
}

#[derive(Serialize, Clone)]
struct PtyOutputEvent<'a> {
    session_id: &'a str,
    /// Base64-encoded bytes (preserves binary / non-UTF8 sequences from the PTY).
    data_b64: String,
}

#[derive(Serialize, Clone)]
struct PtyClosedEvent<'a> {
    session_id: &'a str,
    exit_code: Option<i32>,
}

pub struct PtyManager {
    pub sessions: Mutex<HashMap<String, Arc<PtySession>>>,
    pub sink: Mutex<Option<Arc<dyn EventSink>>>,
}

impl PtyManager {
    pub fn new() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            sink: Mutex::new(None),
        }
    }

    pub async fn set_event_sink(&self, sink: Arc<dyn EventSink>) {
        *self.sink.lock().await = Some(sink);
    }

    pub async fn has_event_sink(&self) -> bool {
        self.sink.lock().await.is_some()
    }

    pub async fn list(&self) -> Vec<SessionSummary> {
        let map = self.sessions.lock().await;
        map.values().map(|s| s.summary()).collect()
    }

    pub async fn peek(&self, session_id: &str, max_bytes: usize) -> Option<String> {
        let map = self.sessions.lock().await;
        let s = map.get(session_id)?.clone();
        drop(map);
        Some(s.tail_lossy_utf8(max_bytes))
    }

    pub async fn snapshot(&self, session_id: &str, max_bytes: usize) -> Option<SessionSnapshot> {
        let map = self.sessions.lock().await;
        let s = map.get(session_id)?.clone();
        drop(map);
        Some(s.snapshot(max_bytes))
    }

    pub async fn write_text(&self, session_id: &str, data: String) -> Result<(), String> {
        let sessions = self.sessions.lock().await;
        let session = sessions
            .get(session_id)
            .cloned()
            .ok_or_else(|| format!("no such session: {session_id}"))?;
        drop(sessions);
        tokio::task::spawn_blocking(move || -> Result<(), String> {
            let mut w = session.writer.lock().unwrap();
            w.write_all(data.as_bytes()).map_err(|e| e.to_string())?;
            w.flush().map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

#[derive(Debug, Clone)]
pub struct SessionSnapshot {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub command_line: String,
    pub command_kind: CommandKind,
    pub terminal_tail: String,
}

pub struct PtySession {
    pub id: String,
    pub title: StdMutex<String>,
    pub created_at: DateTime<Utc>,
    pub last_activity_at: StdMutex<DateTime<Utc>>,
    pub cwd: StdMutex<PathBuf>,
    pub command_line: String,
    pub command_kind: CommandKind,
    pub master: StdMutex<Box<dyn MasterPty + Send>>,
    pub writer: StdMutex<Box<dyn Write + Send>>,
    pub child: StdMutex<Box<dyn Child + Send + Sync>>,
    pub buffer: Arc<StdMutex<RingBuffer>>,
    pub size: StdMutex<(u16, u16)>,
    pub alive: StdMutex<bool>,
}

impl PtySession {
    fn summary(&self) -> SessionSummary {
        let (rows, cols) = *self.size.lock().unwrap();
        SessionSummary {
            id: self.id.clone(),
            title: self.title.lock().unwrap().clone(),
            cwd: self.cwd.lock().unwrap().to_string_lossy().to_string(),
            command_line: self.command_line.clone(),
            command_kind: self.command_kind,
            created_at: self.created_at,
            last_activity_at: *self.last_activity_at.lock().unwrap(),
            rows,
            cols,
            alive: *self.alive.lock().unwrap(),
        }
    }

    pub fn tail_lossy_utf8(&self, max_bytes: usize) -> String {
        let buf = self.buffer.lock().unwrap();
        let bytes = buf.tail(max_bytes);
        String::from_utf8_lossy(&bytes).to_string()
    }

    fn snapshot(&self, max_bytes: usize) -> SessionSnapshot {
        SessionSnapshot {
            id: self.id.clone(),
            title: self.title.lock().unwrap().clone(),
            cwd: self.cwd.lock().unwrap().to_string_lossy().to_string(),
            command_line: self.command_line.clone(),
            command_kind: self.command_kind,
            terminal_tail: self.tail_lossy_utf8(max_bytes),
        }
    }
}

pub struct RingBuffer {
    data: VecDeque<u8>,
    capacity: usize,
}

impl RingBuffer {
    fn new(capacity: usize) -> Self {
        Self {
            data: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        for b in bytes {
            if self.data.len() == self.capacity {
                self.data.pop_front();
            }
            self.data.push_back(*b);
        }
    }

    fn tail(&self, max_bytes: usize) -> Vec<u8> {
        let len = self.data.len().min(max_bytes);
        let start = self.data.len() - len;
        self.data.iter().skip(start).copied().collect()
    }

    fn snapshot(&self) -> Vec<u8> {
        self.data.iter().copied().collect()
    }
}

// ===== Tauri commands =====

#[derive(Debug, Deserialize)]
pub struct PtyOpenArgs {
    pub cwd: Option<String>,
    pub rows: Option<u16>,
    pub cols: Option<u16>,
    pub title: Option<String>,
    /// Shell command to run. Defaults to $SHELL or /bin/zsh.
    pub command: Option<String>,
}

#[tauri::command]
pub async fn pty_list(state: State<'_, Arc<AppState>>) -> Result<Vec<SessionSummary>, String> {
    Ok(state.pty.list().await)
}

pub async fn pty_open_inner(
    state: &Arc<AppState>,
    args: PtyOpenArgs,
) -> Result<SessionSummary, String> {
    let rows = args.rows.unwrap_or(30);
    let cols = args.cols.unwrap_or(100);
    let cwd = args
        .cwd
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")));
    let title = args.title.unwrap_or_else(|| format!("zsh — {}", short_path(&cwd)));

    let shell = args
        .command
        .or_else(|| std::env::var("SHELL").ok())
        .unwrap_or_else(|| "/bin/zsh".into());
    let command_kind = classify_command_kind(&shell);

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| format!("openpty: {e}"))?;

    let mut cmd = CommandBuilder::new(&shell);
    cmd.cwd(&cwd);
    if let Ok(term) = std::env::var("TERM") {
        cmd.env("TERM", term);
    } else {
        cmd.env("TERM", "xterm-256color");
    }
    cmd.env("COLORTERM", "truecolor");
    if let Ok(path) = std::env::var("PATH") {
        cmd.env("PATH", path);
    }
    if let Ok(home) = std::env::var("HOME") {
        cmd.env("HOME", home);
    }
    if let Ok(lang) = std::env::var("LANG") {
        cmd.env("LANG", lang);
    } else {
        cmd.env("LANG", "en_US.UTF-8");
    }
    cmd.env("TIPPI", "1");

    let child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("spawn shell: {e}"))?;

    // Drop the slave handle on the parent side — child has it.
    drop(pair.slave);

    let writer = pair
        .master
        .take_writer()
        .map_err(|e| format!("take_writer: {e}"))?;
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| format!("clone_reader: {e}"))?;

    let id = Uuid::new_v4().to_string();
    let buffer = Arc::new(StdMutex::new(RingBuffer::new(RING_CAPACITY)));

    let session = Arc::new(PtySession {
        id: id.clone(),
        title: StdMutex::new(title),
        created_at: Utc::now(),
        last_activity_at: StdMutex::new(Utc::now()),
        cwd: StdMutex::new(cwd),
        command_line: shell.clone(),
        command_kind,
        master: StdMutex::new(pair.master),
        writer: StdMutex::new(writer),
        child: StdMutex::new(child),
        buffer: buffer.clone(),
        size: StdMutex::new((rows, cols)),
        alive: StdMutex::new(true),
    });

    let sink = state.pty.sink.lock().await.clone();
    spawn_reader(reader, id.clone(), buffer, sink, session.clone());

    state
        .pty
        .sessions
        .lock()
        .await
        .insert(id.clone(), session.clone());

    Ok(session.summary())
}

#[tauri::command]
pub async fn pty_open(
    state: State<'_, Arc<AppState>>,
    args: PtyOpenArgs,
) -> Result<SessionSummary, String> {
    pty_open_inner(&state, args).await
}

fn spawn_reader(
    mut reader: Box<dyn Read + Send>,
    session_id: String,
    buffer: Arc<StdMutex<RingBuffer>>,
    sink: Option<Arc<dyn EventSink>>,
    session: Arc<PtySession>,
) {
    std::thread::spawn(move || {
        let engine = base64::engine::general_purpose::STANDARD;
        let mut chunk = [0u8; 8 * 1024];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let slice = &chunk[..n];
                    {
                        let mut b = buffer.lock().unwrap();
                        b.push(slice);
                    }
                    *session.last_activity_at.lock().unwrap() = Utc::now();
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
                }
                Err(e) => {
                    tracing::warn!(error = ?e, session = %session_id, "pty read error");
                    break;
                }
            }
        }
        *session.alive.lock().unwrap() = false;
        let exit_code = session
            .child
            .lock()
            .unwrap()
            .try_wait()
            .ok()
            .flatten()
            .map(|s| s.exit_code() as i32);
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
    });
}

#[derive(Debug, Deserialize)]
pub struct PtyWriteArgs {
    pub session_id: String,
    pub data: String,
}

#[tauri::command]
pub async fn pty_write(
    state: State<'_, Arc<AppState>>,
    args: PtyWriteArgs,
) -> Result<(), String> {
    state.pty.write_text(&args.session_id, args.data).await
}

#[derive(Debug, Deserialize)]
pub struct PtyResizeArgs {
    pub session_id: String,
    pub rows: u16,
    pub cols: u16,
}

pub async fn pty_resize_inner(
    state: &Arc<AppState>,
    args: PtyResizeArgs,
) -> Result<(), String> {
    let sessions = state.pty.sessions.lock().await;
    let session = sessions
        .get(&args.session_id)
        .cloned()
        .ok_or_else(|| format!("no such session: {}", args.session_id))?;
    drop(sessions);
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let m = session.master.lock().unwrap();
        m.resize(PtySize {
            rows: args.rows,
            cols: args.cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| e.to_string())?;
        *session.size.lock().unwrap() = (args.rows, args.cols);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn pty_resize(
    state: State<'_, Arc<AppState>>,
    args: PtyResizeArgs,
) -> Result<(), String> {
    pty_resize_inner(&state, args).await
}

#[derive(Debug, Deserialize)]
pub struct PtyCloseArgs {
    pub session_id: String,
}

pub async fn pty_close_inner(
    state: &Arc<AppState>,
    args: PtyCloseArgs,
) -> Result<(), String> {
    let mut sessions = state.pty.sessions.lock().await;
    let Some(session) = sessions.remove(&args.session_id) else {
        return Ok(());
    };
    drop(sessions);
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let _ = session.child.lock().unwrap().kill();
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(())
}

#[tauri::command]
pub async fn pty_close(
    state: State<'_, Arc<AppState>>,
    args: PtyCloseArgs,
) -> Result<(), String> {
    pty_close_inner(&state, args).await
}

#[derive(Debug, Deserialize)]
pub struct PtyRenameArgs {
    pub session_id: String,
    pub title: String,
}

pub async fn pty_rename_inner(
    state: &Arc<AppState>,
    args: PtyRenameArgs,
) -> Result<(), String> {
    let sessions = state.pty.sessions.lock().await;
    let session = sessions
        .get(&args.session_id)
        .cloned()
        .ok_or_else(|| format!("no such session: {}", args.session_id))?;
    drop(sessions);
    *session.title.lock().unwrap() = args.title;
    Ok(())
}

#[tauri::command]
pub async fn pty_rename(
    state: State<'_, Arc<AppState>>,
    args: PtyRenameArgs,
) -> Result<(), String> {
    pty_rename_inner(&state, args).await
}

#[derive(Debug, Deserialize)]
pub struct PtyReplayArgs {
    pub session_id: String,
}

#[derive(Debug, Serialize)]
pub struct PtyReplay {
    pub session_id: String,
    pub data_b64: String,
}

/// Replay the entire ring buffer to the frontend.
/// Used when a tab is re-attached (e.g., after the window was hidden).
pub async fn pty_replay_inner(
    state: &Arc<AppState>,
    args: PtyReplayArgs,
) -> Result<PtyReplay, String> {
    let sessions = state.pty.sessions.lock().await;
    let session = sessions
        .get(&args.session_id)
        .cloned()
        .ok_or_else(|| format!("no such session: {}", args.session_id))?;
    drop(sessions);
    let snapshot = session.buffer.lock().unwrap().snapshot();
    let safe = strip_terminal_queries(&snapshot);
    let engine = base64::engine::general_purpose::STANDARD;
    Ok(PtyReplay {
        session_id: args.session_id,
        data_b64: engine.encode(&safe),
    })
}

#[tauri::command]
pub async fn pty_replay(
    state: State<'_, Arc<AppState>>,
    args: PtyReplayArgs,
) -> Result<PtyReplay, String> {
    pty_replay_inner(&state, args).await
}

/// Remove terminal *query* sequences from a buffer before it is replayed into
/// a freshly-created xterm.
///
/// Background: programs in scrollback (zsh prompt themes, claude/codex TUIs)
/// emit device-attribute / status requests — `ESC [ c` (DA1/DA2/DA3),
/// `ESC [ 6 n` (cursor position), `ESC [ 5 n` (DSR), `ESC Z`. When `pty_replay`
/// writes the raw ring buffer back, xterm parses these *stale* requests and
/// dutifully answers (e.g. `ESC [ ? 1 ; 2 c`) via `onData`, which we forward
/// straight into the live shell — the `2c1;` garbage / flicker loop.
///
/// We only strip on replay. Live output keeps every query intact so
/// interactive programs still get their answers in real time.
///
/// SGR colours, cursor movement, clears, etc. are preserved: only CSI
/// sequences whose final byte is `c` or `n`, and the 2-byte `ESC Z`, are
/// dropped. Those finals are exclusively reply-eliciting in ECMA-48/xterm.
fn strip_terminal_queries(bytes: &[u8]) -> Vec<u8> {
    const ESC: u8 = 0x1b;
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b != ESC {
            out.push(b);
            i += 1;
            continue;
        }
        match bytes.get(i + 1) {
            // CSI: ESC '[' params/intermediates final(0x40..=0x7E)
            Some(b'[') => {
                let mut j = i + 2;
                while j < bytes.len() && !(0x40..=0x7e).contains(&bytes[j]) {
                    j += 1;
                }
                match bytes.get(j) {
                    Some(&final_byte) => {
                        if final_byte == b'c' || final_byte == b'n' {
                            // Drop the whole query sequence.
                            i = j + 1;
                        } else {
                            out.extend_from_slice(&bytes[i..=j]);
                            i = j + 1;
                        }
                    }
                    // Truncated CSI at the buffer head/tail — emit verbatim.
                    None => {
                        out.extend_from_slice(&bytes[i..]);
                        i = bytes.len();
                    }
                }
            }
            // ESC Z — obsolete "identify terminal" (DA) request.
            Some(b'Z') => {
                i += 2;
            }
            // Some other ESC sequence (or trailing lone ESC) — keep as-is.
            _ => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

fn short_path(p: &PathBuf) -> String {
    if let Some(home) = dirs::home_dir() {
        if let Ok(stripped) = p.strip_prefix(&home) {
            return format!("~/{}", stripped.display());
        }
    }
    p.display().to_string()
}

pub fn classify_command_kind(command: &str) -> CommandKind {
    let first = command
        .split_whitespace()
        .next()
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match first.as_str() {
        "claude" => CommandKind::Claude,
        "codex" => CommandKind::Codex,
        "ssh" => CommandKind::Ssh,
        "bash" | "zsh" | "fish" | "sh" => CommandKind::Bash,
        _ => CommandKind::Custom,
    }
}

impl CommandKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CommandKind::Bash => "bash",
            CommandKind::Ssh => "ssh",
            CommandKind::Claude => "claude",
            CommandKind::Codex => "codex",
            CommandKind::Custom => "custom",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_removes_device_attribute_and_status_queries() {
        // DA1 request, DA2 request, DSR, CPR request, ESC Z.
        let input = b"a\x1b[c b\x1b[>c c\x1b[5n d\x1b[6n e\x1bZ f";
        assert_eq!(strip_terminal_queries(input), b"a b c d e f");
    }

    #[test]
    fn strip_preserves_colours_cursor_moves_and_clears() {
        // SGR red, cursor home, clear screen, reset — none elicit a reply.
        let input = b"\x1b[31mred\x1b[0m\x1b[2J\x1b[H\x1b[1;1Hdone";
        assert_eq!(strip_terminal_queries(input), input.to_vec());
    }

    #[test]
    fn strip_drops_da_response_left_in_scrollback() {
        // The reply form itself ends in 'c' too — harmless to drop, and it
        // avoids showing stray "?1;2c" if it ever lands in the buffer.
        assert_eq!(strip_terminal_queries(b"x\x1b[?1;2cy"), b"xy");
    }

    #[test]
    fn strip_keeps_truncated_trailing_csi() {
        // Ring buffer may begin/end mid-sequence; don't corrupt the tail.
        let input = b"hello\x1b[3";
        assert_eq!(strip_terminal_queries(input), input.to_vec());
    }

    #[test]
    fn classifies_common_terminal_commands() {
        assert_eq!(classify_command_kind("/bin/zsh"), CommandKind::Bash);
        assert_eq!(classify_command_kind("bash"), CommandKind::Bash);
        assert_eq!(classify_command_kind("ssh user@example.com"), CommandKind::Ssh);
        assert_eq!(classify_command_kind("claude"), CommandKind::Claude);
        assert_eq!(classify_command_kind("/opt/homebrew/bin/codex exec hi"), CommandKind::Codex);
        assert_eq!(classify_command_kind("python script.py"), CommandKind::Custom);
    }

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
}
