use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::time::timeout;

/// macOS GUI apps launched from Finder/Dock do NOT inherit the login shell's
/// PATH (~/.zshrc is never sourced), so globally-installed `claude`/`codex`
/// (npm -g, pnpm, homebrew, …) are invisible to a bare `Command::new("claude")`
/// even though they run fine in a normal terminal.
///
/// Build a PATH = process PATH ∪ the well-known install locations that exist.
/// Deterministic and hang-free (unlike probing an interactive login shell).
fn augmented_path() -> OsString {
    let mut dirs: Vec<String> = Vec::new();
    if let Ok(p) = std::env::var("PATH") {
        dirs.extend(p.split(':').map(str::to_string));
    }
    let mut add = |d: String| {
        if !d.is_empty() && !dirs.contains(&d) && Path::new(&d).is_dir() {
            dirs.push(d);
        }
    };
    // Homebrew (Apple Silicon + Intel), system, common user bins.
    for d in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
    ] {
        add(d.to_string());
    }
    if let Ok(home) = std::env::var("HOME") {
        for rel in [
            ".local/bin",
            ".npm-global/bin",
            ".cargo/bin",
            ".volta/bin",
            ".bun/bin",
            ".deno/bin",
            "Library/pnpm",          // pnpm global bin on macOS
            ".local/share/pnpm",     // pnpm global bin (XDG)
            ".local/state/fnm_multishells", // fnm (best-effort parent)
            "n/bin",                 // n version manager
        ] {
            add(format!("{home}/{rel}"));
        }
    }
    OsString::from(dirs.join(":"))
}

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
    command.env("PATH", augmented_path());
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
    command.env("PATH", augmented_path());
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
