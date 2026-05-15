use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::time::timeout;

use crate::state::AppState;

const DEFAULT_TIMEOUT_SECS: u64 = 20;
const MAX_OUTPUT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellSafety {
    ReadOnly,
    NeedsApproval,
}

#[derive(Debug, Serialize)]
pub struct ShellCommandResult {
    pub command: String,
    pub cwd: String,
    pub safety: ShellSafety,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

#[derive(Debug, Deserialize)]
pub struct RunShellCommandArgs {
    pub command: String,
    pub cwd: Option<String>,
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub allow_unsafe: bool,
}

#[tauri::command]
pub async fn shell_run(
    _state: State<'_, Arc<AppState>>,
    args: RunShellCommandArgs,
) -> Result<ShellCommandResult, String> {
    run_shell_command(args).await
}

pub async fn run_shell_command(
    args: RunShellCommandArgs,
) -> Result<ShellCommandResult, String> {
    let command = args.command.trim().to_string();
    if command.is_empty() {
        return Err("command is empty".into());
    }
    let safety = classify_shell_safety(&command);
    if safety == ShellSafety::NeedsApproval && !args.allow_unsafe {
        return Err(
            "command may modify system state; ask the user for confirmation and retry with allow_unsafe=true".into(),
        );
    }

    let cwd = args
        .cwd
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let cwd = cwd.canonicalize().map_err(|e| format!("invalid cwd: {e}"))?;

    let mut child = Command::new("/bin/zsh");
    child
        .arg("-lc")
        .arg(&command)
        .current_dir(&cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = child.spawn().map_err(|e| format!("spawn shell: {e}"))?;
    let mut stdout = child.stdout.take().ok_or("missing stdout pipe")?;
    let mut stderr = child.stderr.take().ok_or("missing stderr pipe")?;

    let out_task = tokio::spawn(async move { read_limited(&mut stdout).await });
    let err_task = tokio::spawn(async move { read_limited(&mut stderr).await });
    let timeout_secs = args.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS).clamp(1, 300);

    let wait = timeout(Duration::from_secs(timeout_secs), child.wait()).await;
    let (exit_code, timed_out) = match wait {
        Ok(Ok(status)) => (status.code(), false),
        Ok(Err(e)) => return Err(format!("wait shell: {e}")),
        Err(_) => {
            let _ = child.kill().await;
            (None, true)
        }
    };

    let stdout = out_task
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let stderr = err_task
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;

    Ok(ShellCommandResult {
        command,
        cwd: cwd.to_string_lossy().to_string(),
        safety,
        exit_code,
        stdout: String::from_utf8_lossy(&stdout).to_string(),
        stderr: String::from_utf8_lossy(&stderr).to_string(),
        timed_out,
    })
}

async fn read_limited<R: tokio::io::AsyncRead + Unpin>(reader: &mut R) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        let remaining = MAX_OUTPUT_BYTES.saturating_sub(out.len());
        if remaining > 0 {
            out.extend_from_slice(&buf[..n.min(remaining)]);
        }
    }
    Ok(out)
}

pub fn classify_shell_safety(command: &str) -> ShellSafety {
    let lowered = command.to_ascii_lowercase();
    let first = lowered.split_whitespace().next().unwrap_or("");
    let read_only = matches!(
        first,
        "pwd"
            | "ls"
            | "find"
            | "rg"
            | "grep"
            | "cat"
            | "head"
            | "tail"
            | "wc"
            | "sed"
            | "awk"
            | "git"
            | "tree"
            | "du"
            | "df"
            | "date"
            | "which"
            | "where"
            | "type"
            | "echo"
    );
    let risky_markers = [
        " rm ",
        "rm -",
        " mv ",
        " cp ",
        " >",
        ">>",
        " tee ",
        " chmod ",
        " chown ",
        " mkdir ",
        " touch ",
        " npm install",
        " pnpm install",
        " cargo install",
        " git commit",
        " git push",
        " git reset",
        " git checkout",
        " curl ",
        " wget ",
        " python ",
        " python3 ",
        " node ",
    ];
    let padded = format!(" {lowered} ");
    if read_only && !risky_markers.iter().any(|marker| padded.contains(marker)) {
        ShellSafety::ReadOnly
    } else {
        ShellSafety::NeedsApproval
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_read_only_commands() {
        assert_eq!(classify_shell_safety("pwd"), ShellSafety::ReadOnly);
        assert_eq!(classify_shell_safety("ls -la"), ShellSafety::ReadOnly);
        assert_eq!(classify_shell_safety("rg Tippi src"), ShellSafety::ReadOnly);
        assert_eq!(classify_shell_safety("git status --short"), ShellSafety::ReadOnly);
    }

    #[test]
    fn classifies_state_changing_commands_as_needing_approval() {
        assert_eq!(classify_shell_safety("rm file"), ShellSafety::NeedsApproval);
        assert_eq!(classify_shell_safety("echo hi > file"), ShellSafety::NeedsApproval);
        assert_eq!(classify_shell_safety("pnpm install"), ShellSafety::NeedsApproval);
        assert_eq!(classify_shell_safety("git commit -m test"), ShellSafety::NeedsApproval);
    }
}
