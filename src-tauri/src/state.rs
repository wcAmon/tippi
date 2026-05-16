use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::{oneshot, Mutex, RwLock};

use crate::chat::ChatState;
use crate::config::Config;
use crate::delegate::{detect_all, Capabilities};
use crate::mlx::MlxServer;
use crate::events::{EventSink, NoopSink};
use crate::pty::PtyManager;

pub type ScreenshotWaiters =
    Arc<Mutex<HashMap<String, oneshot::Sender<Result<String, String>>>>>;

pub struct AppState {
    pub config: Arc<RwLock<Config>>,
    pub pty: Arc<PtyManager>,
    pub mlx: Arc<MlxServer>,
    pub chat: Arc<ChatState>,
    pub capabilities: Arc<RwLock<Capabilities>>,
    pub http: reqwest::Client,
    pub data_dir: PathBuf,
    pub notes_dir: PathBuf,
    pub checkpoints_dir: PathBuf,
    pub sessions_dir: PathBuf,
    pub memory_path: PathBuf,
    /// In-flight screenshot requests: when a screenshot_terminal tool fires we
    /// emit an event to the frontend, register a oneshot sender here, and await
    /// the response from a `screenshot_response` Tauri command.
    pub screenshot_waiters: ScreenshotWaiters,
    /// Event egress. Defaults to a no-op sink until `boot` injects the real
    /// one (TauriSink for desktop, WsSink for headless). Lazy-injected like
    /// `capabilities`, since the desktop sink needs the AppHandle from setup.
    pub events: RwLock<Arc<dyn EventSink>>,
}

impl AppState {
    pub fn new() -> Self {
        let data_dir = data_dir();
        let notes_dir = data_dir.join("notes");
        let checkpoints_dir = data_dir.join("checkpoints");
        let sessions_dir = data_dir.join("sessions");
        let memory_path = data_dir.join("memory.md");
        std::fs::create_dir_all(&notes_dir).ok();
        std::fs::create_dir_all(&checkpoints_dir).ok();
        std::fs::create_dir_all(&sessions_dir).ok();

        let config = Config::load_or_default(&data_dir);
        let http = reqwest::Client::builder()
            .user_agent("Tippi/0.1")
            .build()
            .expect("reqwest client");

        // Quick CLI sniff so the front door is filled in. Real detection happens
        // off the critical path in `boot()`.
        let empty_caps = Capabilities {
            claude: crate::delegate::CliCapability {
                name: "claude".into(),
                command: "claude".into(),
                installed: false,
                version: None,
                how_to_install: "npm install -g @anthropic-ai/claude-code".into(),
            },
            codex: crate::delegate::CliCapability {
                name: "codex".into(),
                command: "codex".into(),
                installed: false,
                version: None,
                how_to_install: "npm install -g @openai/codex (or see https://github.com/openai/codex)".into(),
            },
        };

        Self {
            config: Arc::new(RwLock::new(config)),
            pty: Arc::new(PtyManager::new()),
            mlx: Arc::new(MlxServer::new()),
            chat: Arc::new(ChatState::new()),
            capabilities: Arc::new(RwLock::new(empty_caps)),
            http,
            data_dir,
            notes_dir,
            checkpoints_dir,
            sessions_dir,
            memory_path,
            screenshot_waiters: Arc::new(Mutex::new(HashMap::new())),
            events: RwLock::new(Arc::new(NoopSink)),
        }
    }

    pub async fn events(&self) -> Arc<dyn EventSink> {
        self.events.read().await.clone()
    }

    pub async fn set_events(&self, sink: Arc<dyn EventSink>) {
        *self.events.write().await = sink;
    }

    pub async fn boot(&self) {
        // Wire PTY events to the frontend.
        self.pty.set_event_sink(self.events().await).await;

        // Detect available delegate CLIs so Tippi knows what backup she has.
        let caps = detect_all().await;
        tracing::info!(
            claude = caps.claude.installed,
            codex = caps.codex.installed,
            "delegate CLI detection"
        );
        *self.capabilities.write().await = caps;

        // Try to start the MLX server if a model is configured.
        let cfg = self.config.read().await.clone();
        if cfg.mlx.auto_start {
            if let Err(e) = self.mlx.start(&cfg.mlx, self.events().await).await {
                tracing::warn!(error = ?e, "MLX server failed to start; Tippi chat will be offline");
            }
        }

        // Restore most recent chat session from disk.
        crate::chat::load_latest_session(self).await;
    }
}

pub fn data_dir() -> PathBuf {
    // ~/Library/Application Support/Tippi on macOS, $XDG_DATA_HOME/Tippi elsewhere.
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("Tippi");
    std::fs::create_dir_all(&dir).ok();
    dir
}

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
        crate::events::emit(st.events().await.as_ref(), "x", 1);
        let sink = Arc::new(NullSink::default());
        st.set_events(sink.clone()).await;
        crate::events::emit(st.events().await.as_ref(), "y", 2);
        assert_eq!(*sink.0.lock().unwrap(), 1);
    }
}
