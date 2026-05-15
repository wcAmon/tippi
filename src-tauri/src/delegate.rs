use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::time::timeout;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CliCapability {
    pub name: String,
    pub command: String,
    pub installed: bool,
    pub version: Option<String>,
    pub how_to_install: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Capabilities {
    pub claude: CliCapability,
    pub codex: CliCapability,
}

pub async fn detect_all() -> Capabilities {
    Capabilities {
        claude: probe(
            "claude",
            "claude",
            &["--version"],
            "npm install -g @anthropic-ai/claude-code",
        )
        .await,
        codex: probe(
            "codex",
            "codex",
            &["--version"],
            "npm install -g @openai/codex (or see https://github.com/openai/codex)",
        )
        .await,
    }
}

async fn probe(
    name: &str,
    cmd: &str,
    version_args: &[&str],
    how_to_install: &str,
) -> CliCapability {
    let mut command = Command::new(cmd);
    command.args(version_args);
    let result = timeout(Duration::from_secs(4), command.output()).await;
    match result {
        Ok(Ok(out)) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let version = first_nonempty(&[stdout.as_str(), stderr.as_str()])
                .map(|s| s.lines().next().unwrap_or(s).to_string());
            CliCapability {
                name: name.into(),
                command: cmd.into(),
                installed: true,
                version,
                how_to_install: how_to_install.into(),
            }
        }
        _ => CliCapability {
            name: name.into(),
            command: cmd.into(),
            installed: false,
            version: None,
            how_to_install: how_to_install.into(),
        },
    }
}

fn first_nonempty<'a>(candidates: &'a [&'a str]) -> Option<&'a str> {
    candidates.iter().copied().find(|s| !s.is_empty())
}

/// Invoke Claude Code CLI in non-interactive mode.
/// We run `claude -p "<prompt>"` and return stdout.
pub async fn ask_claude(prompt: &str, timeout_secs: u64) -> Result<String, String> {
    run_cli(
        "claude",
        &["-p", prompt, "--output-format", "text"],
        timeout_secs,
    )
    .await
}

/// Invoke OpenAI Codex CLI in non-interactive mode.
/// Default form: `codex exec "<prompt>"`. If that fails users can adjust via config.
pub async fn ask_codex(prompt: &str, timeout_secs: u64) -> Result<String, String> {
    run_cli("codex", &["exec", prompt], timeout_secs).await
}

async fn run_cli(cmd: &str, args: &[&str], timeout_secs: u64) -> Result<String, String> {
    let mut command = Command::new(cmd);
    command.args(args);
    let fut = command.output();
    let out = timeout(Duration::from_secs(timeout_secs), fut)
        .await
        .map_err(|_| format!("{cmd} timed out after {timeout_secs}s"))?
        .map_err(|e| format!("{cmd} failed to spawn: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "{cmd} exited {}: {stderr}",
            out.status.code().unwrap_or(-1)
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}
