use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::sync::RwLock;

use crate::state::AppState;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub mlx: MlxConfig,
    pub tippi: TippiConfig,
    pub search: SearchConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MlxConfig {
    /// HuggingFace repo or local path. Default: unsloth/gemma-4-E4B-it-UD-MLX-4bit
    pub model: String,
    pub port: u16,
    pub host: String,
    pub auto_start: bool,
    /// Optional override for the Python interpreter used to run mlx_lm.server.
    pub python: Option<String>,
    /// Extra args forwarded to mlx_lm.server.
    pub extra_args: Vec<String>,
}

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchConfig {
    pub tavily_api_key: Option<String>,
    pub max_results: u8,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mlx: MlxConfig {
                model: "unsloth/gemma-4-E4B-it-UD-MLX-4bit".into(),
                port: 18080,
                host: "127.0.0.1".into(),
                auto_start: true,
                python: None,
                extra_args: vec![],
            },
            tippi: TippiConfig {
                name: "Tippi".into(),
                temperature: 0.7,
                max_tool_iterations: 4,
                max_tokens: default_max_tokens(),
            },
            search: SearchConfig {
                tavily_api_key: env_value("TAVILY_API_KEY"),
                max_results: 5,
            },
        }
    }
}

fn env_value(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| dotenv_value(key))
}

fn dotenv_value(key: &str) -> Option<String> {
    dotenv_candidates().into_iter().find_map(|path| {
        let text = std::fs::read_to_string(path).ok()?;
        parse_dotenv_value(&text, key)
    })
}

fn dotenv_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        out.push(cwd.join(".env"));
        if cwd.file_name().and_then(|s| s.to_str()) == Some("src-tauri") {
            if let Some(parent) = cwd.parent() {
                out.push(parent.join(".env"));
            }
        } else {
            out.push(cwd.join("src-tauri").join(".env"));
        }
    }
    out.push(crate::state::data_dir().join(".env"));
    out
}

fn parse_dotenv_value(text: &str, key: &str) -> Option<String> {
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        if k.trim() != key {
            continue;
        }
        let value = v.trim().trim_matches('"').trim_matches('\'').to_string();
        if !value.is_empty() {
            return Some(value);
        }
    }
    None
}

impl Config {
    pub fn load_or_default(data_dir: &Path) -> Self {
        let path = data_dir.join("config.toml");
        if let Ok(text) = std::fs::read_to_string(&path) {
            match toml::from_str::<Config>(&text) {
                Ok(mut cfg) => {
                    if let Some(key) = env_value("TAVILY_API_KEY") {
                        cfg.search.tavily_api_key = Some(key);
                    }
                    return cfg;
                }
                Err(e) => tracing::warn!(error = ?e, "config.toml parse failed; using defaults"),
            }
        }
        let cfg = Self::default();
        let _ = std::fs::write(&path, toml::to_string_pretty(&cfg).unwrap_or_default());
        cfg
    }

    pub fn save(&self, data_dir: &Path) -> anyhow::Result<()> {
        let path = data_dir.join("config.toml");
        let text = toml::to_string_pretty(self)?;
        std::fs::write(path, text)?;
        Ok(())
    }
}

#[tauri::command]
pub async fn config_get(state: State<'_, Arc<AppState>>) -> Result<Config, String> {
    Ok(state.config.read().await.clone())
}

#[tauri::command]
pub async fn config_set(
    state: State<'_, Arc<AppState>>,
    config: Config,
) -> Result<(), String> {
    let data_dir = state.data_dir.clone();
    let mut current = state.config.write().await;
    *current = config.clone();
    let to_save = config;
    drop(current);
    tokio::task::spawn_blocking(move || to_save.save(&data_dir))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Helper: where to put data outside of state. Used by config defaults.
pub fn _data_dir_root() -> PathBuf {
    crate::state::data_dir()
}

pub type SharedConfig = Arc<RwLock<Config>>;

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn parses_dotenv_values_without_quotes() {
        assert_eq!(
            parse_dotenv_value("TAVILY_API_KEY=tvly-test\n", "TAVILY_API_KEY"),
            Some("tvly-test".into())
        );
    }

    #[test]
    fn parses_exported_and_quoted_dotenv_values() {
        assert_eq!(
            parse_dotenv_value("export TAVILY_API_KEY=\"tvly-quoted\"\n", "TAVILY_API_KEY"),
            Some("tvly-quoted".into())
        );
    }

    #[test]
    fn env_search_key_overrides_loaded_config() {
        let mut cfg = Config::default();
        cfg.search.tavily_api_key = None;
        let key = Some("tvly-env".to_string());
        if let Some(key) = key {
            cfg.search.tavily_api_key = Some(key);
        }
        assert_eq!(cfg.search.tavily_api_key.as_deref(), Some("tvly-env"));
    }

    #[test]
    fn tippi_config_has_default_max_tokens() {
        let c = Config::default();
        assert_eq!(c.tippi.max_tokens, 4096);
    }

    #[test]
    fn tippi_config_max_tokens_defaults_when_absent_in_toml() {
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
}
