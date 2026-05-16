use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use crate::events::{emit as emit_event, EventSink};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use tokio::time::sleep;

use crate::config::{MlxBackend, MlxConfig};

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MlxStatus {
    Idle,
    Starting { model: String },
    Ready { endpoint: String, model: String },
    Error { message: String },
    Stopped,
}

pub struct MlxServer {
    child: Mutex<Option<Child>>,
    status: Mutex<MlxStatus>,
    endpoint: Mutex<Option<String>>,
}

impl MlxServer {
    pub fn new() -> Self {
        Self {
            child: Mutex::new(None),
            status: Mutex::new(MlxStatus::Idle),
            endpoint: Mutex::new(None),
        }
    }

    pub async fn status(&self) -> MlxStatus {
        self.status.lock().await.clone()
    }

    pub async fn endpoint(&self) -> Option<String> {
        self.endpoint.lock().await.clone()
    }

    pub async fn start(self: &Arc<Self>, cfg: &MlxConfig, sink: Arc<dyn EventSink>) -> anyhow::Result<()> {
        let endpoint = format!("http://{}:{}", cfg.host, cfg.port);
        {
            let mut s = self.status.lock().await;
            *s = MlxStatus::Starting { model: cfg.model.clone() };
            emit_event(sink.as_ref(), "mlx-status", &*s);
        }
        *self.endpoint.lock().await = Some(endpoint.clone());

        // If something is already serving on the port, treat it as ready.
        if probe(&endpoint).await {
            self.set_ready(&sink, endpoint.clone(), &cfg.model).await;
            return Ok(());
        }

        let mut cmd = build_mlx_command(cfg);
        cmd.kill_on_drop(true);
        cmd.stdout(std::process::Stdio::null());
        cmd.stderr(std::process::Stdio::piped());

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let msg = format!(
                    "could not start inference server: {e}\n試試看：{}",
                    install_hint(cfg)
                );
                tracing::error!(error = ?e, "spawn mlx_lm.server failed");
                let mut s = self.status.lock().await;
                *s = MlxStatus::Error { message: msg.clone() };
                emit_event(sink.as_ref(), "mlx-status", &*s);
                return Err(anyhow::anyhow!(msg));
            }
        };

        // Capture stderr so failures surface in the logs.
        if let Some(stderr) = child.stderr.take() {
            use tokio::io::{AsyncBufReadExt, BufReader};
            let sink_clone = sink.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::info!(target: "mlx", "{line}");
                    emit_event(sink_clone.as_ref(), "mlx-log", line);
                }
            });
        }

        // Probe until the OpenAI-compatible endpoint answers, or we give up.
        let sink_clone = sink.clone();
        let this = self.clone();
        let endpoint_clone = endpoint.clone();
        let model_name = cfg.model.clone();
        tokio::spawn(async move {
            for attempt in 0..120 {
                if probe(&endpoint_clone).await {
                    this.set_ready(&sink_clone, endpoint_clone.clone(), &model_name).await;
                    return;
                }
                if attempt > 5 {
                    // Check if process died.
                    let mut guard = this.child.lock().await;
                    if let Some(child) = guard.as_mut() {
                        if let Ok(Some(_status)) = child.try_wait() {
                            let mut s = this.status.lock().await;
                            *s = MlxStatus::Error {
                                message: "inference server exited; check console logs (llama-server / mlx server installed?)".into(),
                            };
                            emit_event(sink_clone.as_ref(), "mlx-status", &*s);
                            return;
                        }
                    }
                }
                sleep(Duration::from_secs(1)).await;
            }
            let mut s = this.status.lock().await;
            *s = MlxStatus::Error {
                message: "mlx_lm.server did not become ready within 120s".into(),
            };
            emit_event(sink_clone.as_ref(), "mlx-status", &*s);
        });

        *self.child.lock().await = Some(child);
        Ok(())
    }

    async fn set_ready(&self, sink: &Arc<dyn EventSink>, endpoint: String, model: &str) {
        let mut s = self.status.lock().await;
        *s = MlxStatus::Ready {
            endpoint: endpoint.clone(),
            model: model.into(),
        };
        emit_event(sink.as_ref(), "mlx-status", &*s);
        tracing::info!(endpoint = %endpoint, "MLX server ready");
    }

    pub async fn stop(&self) {
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.kill().await;
        }
        let mut s = self.status.lock().await;
        *s = MlxStatus::Stopped;
    }
}

async fn probe(endpoint: &str) -> bool {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    matches!(
        client.get(format!("{endpoint}/v1/models")).send().await,
        Ok(r) if r.status().is_success()
    )
}

/// GUI apps launched from Finder don't inherit interactive shell PATH, so they
/// can't see uv-installed binaries under `~/.local/bin`. Augment PATH before
/// spawning so the MLX binary is reachable in both `tauri dev` and bundled .app.
fn enriched_path() -> String {
    let mut entries: Vec<String> = Vec::new();
    if let Some(home) = dirs::home_dir() {
        entries.push(home.join(".local/bin").to_string_lossy().to_string());
        entries.push(home.join(".cargo/bin").to_string_lossy().to_string());
    }
    entries.push("/opt/homebrew/bin".to_string());
    entries.push("/usr/local/bin".to_string());
    entries.push("/usr/bin".to_string());
    entries.push("/bin".to_string());
    if let Ok(existing) = std::env::var("PATH") {
        entries.push(existing);
    }
    entries.join(":")
}

/// Try to locate `mlx_lm.server` on PATH (after enrichment) and return its
/// absolute path if found. Avoids relying on the spawned process's PATH lookup.
fn locate_binary(name: &str) -> Option<std::path::PathBuf> {
    for dir in enriched_path().split(':') {
        if dir.is_empty() {
            continue;
        }
        let candidate = std::path::Path::new(dir).join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Backend-appropriate install hint for error messages.
fn install_hint(cfg: &MlxConfig) -> &'static str {
    match cfg.backend() {
        MlxBackend::Llama => "`brew install llama.cpp`",
        MlxBackend::Mlx => "`uv tool install --python 3.12 mlx-vlm`",
    }
}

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

/// Decide how to launch the MLX server. We prefer `mlx-vlm` because Gemma 4 is
/// multimodal — only the VLM server handles vision/audio inputs; `mlx-lm` ships
/// only the text path. The VLM server is OpenAI-compatible so existing text
/// clients work transparently.
///
/// Resolution order:
///   1. User explicitly configured `mlx.python` → use `python -m mlx_vlm.server`
///   2. `mlx_vlm.server` binary on PATH → call directly (after `uv tool install mlx-vlm`)
///   3. `mlx_lm.server` binary on PATH → fallback for users who only need text
///   4. `python3 -m mlx_vlm.server` as a last resort
fn build_mlx_native_command(cfg: &MlxConfig) -> Command {
    let mut cmd = match cfg.python.as_deref() {
        Some(py) => {
            let mut c = Command::new(py);
            c.arg("-m").arg("mlx_vlm.server");
            c
        }
        None => {
            if let Some(path) = locate_binary("mlx_vlm.server") {
                Command::new(path)
            } else if let Some(path) = locate_binary("mlx_lm.server") {
                tracing::warn!(
                    "mlx_vlm.server not found; falling back to mlx_lm.server (text-only)"
                );
                Command::new(path)
            } else {
                let mut c = Command::new("python3");
                c.arg("-m").arg("mlx_vlm.server");
                c
            }
        }
    };
    cmd.arg("--model").arg(&cfg.model);
    cmd.arg("--host").arg(&cfg.host);
    cmd.arg("--port").arg(cfg.port.to_string());
    for a in &cfg.extra_args {
        cmd.arg(a);
    }
    cmd.env("PATH", enriched_path());
    cmd
}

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

    #[tokio::test]
    async fn start_with_sink_does_not_panic_when_binary_missing() {
        use crate::events::EventSink;
        use serde_json::Value;
        struct S;
        impl EventSink for S { fn emit_value(&self, _e: &str, _p: Value) {} }
        let mut cfg = Config::default().mlx;
        cfg.model = "/definitely/not/here/model.gguf".into();
        cfg.port = 0;
        let server = std::sync::Arc::new(MlxServer::new());
        let sink: std::sync::Arc<dyn EventSink> = std::sync::Arc::new(S);
        let _ = server.start(&cfg, sink).await;
    }
}
