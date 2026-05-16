use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

use crate::pty::CommandKind;
use crate::state::AppState;

const DEFAULT_TAIL_BYTES: usize = 12 * 1024;

#[derive(Debug, Clone)]
pub struct CheckpointDraft {
    pub session_id: String,
    pub title: Option<String>,
    pub cwd: String,
    pub command_line: String,
    pub command_kind: CommandKind,
    pub goal: Option<String>,
    pub summary: Option<String>,
    pub next_step: Option<String>,
    pub terminal_tail: String,
}

#[derive(Debug, Serialize)]
pub struct CheckpointSummary {
    pub id: String,
    pub title: String,
    pub session_id: String,
    pub cwd: String,
    pub command_kind: CommandKind,
    pub updated_at: DateTime<Utc>,
    pub preview: String,
}

#[derive(Debug, Serialize)]
pub struct Checkpoint {
    pub id: String,
    pub title: String,
    pub session_id: String,
    pub cwd: String,
    pub command_kind: CommandKind,
    pub command_line: String,
    pub content: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct CheckpointSaveFromSessionArgs {
    pub session_id: String,
    pub title: Option<String>,
    pub goal: Option<String>,
    pub summary: Option<String>,
    pub next_step: Option<String>,
    pub max_bytes: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct CheckpointIdArgs {
    pub id: String,
}

pub async fn checkpoint_save_from_session_inner(
    state: &Arc<AppState>,
    args: CheckpointSaveFromSessionArgs,
) -> Result<Checkpoint, String> {
    let snapshot = state
        .pty
        .snapshot(&args.session_id, args.max_bytes.unwrap_or(DEFAULT_TAIL_BYTES))
        .await
        .ok_or_else(|| format!("no session {}", args.session_id))?;

    let draft = CheckpointDraft {
        session_id: snapshot.id,
        title: args.title.or_else(|| Some(snapshot.title)),
        cwd: snapshot.cwd,
        command_line: snapshot.command_line,
        command_kind: snapshot.command_kind,
        goal: args.goal,
        summary: args.summary,
        next_step: args.next_step,
        terminal_tail: snapshot.terminal_tail,
    };
    save_checkpoint_from_draft(state.checkpoints_dir.clone(), draft)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn checkpoint_save_from_session(
    state: State<'_, Arc<AppState>>,
    args: CheckpointSaveFromSessionArgs,
) -> Result<Checkpoint, String> {
    checkpoint_save_from_session_inner(&state, args).await
}

pub async fn checkpoint_list_inner(
    state: &Arc<AppState>,
) -> Result<Vec<CheckpointSummary>, String> {
    let dir = state.checkpoints_dir.clone();
    tokio::task::spawn_blocking(move || list_checkpoints_blocking(&dir))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn checkpoint_list(
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<CheckpointSummary>, String> {
    checkpoint_list_inner(&state).await
}

pub async fn checkpoint_read_inner(
    state: &Arc<AppState>,
    args: CheckpointIdArgs,
) -> Result<Checkpoint, String> {
    let path = state.checkpoints_dir.join(format!("{}.md", sanitize_id(&args.id)));
    tokio::task::spawn_blocking(move || read_checkpoint_blocking(&path, &args.id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn checkpoint_read(
    state: State<'_, Arc<AppState>>,
    args: CheckpointIdArgs,
) -> Result<Checkpoint, String> {
    checkpoint_read_inner(&state, args).await
}

pub async fn checkpoint_delete_inner(
    state: &Arc<AppState>,
    args: CheckpointIdArgs,
) -> Result<(), String> {
    let path = state.checkpoints_dir.join(format!("{}.md", sanitize_id(&args.id)));
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        if path.exists() {
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn checkpoint_delete(
    state: State<'_, Arc<AppState>>,
    args: CheckpointIdArgs,
) -> Result<(), String> {
    checkpoint_delete_inner(&state, args).await
}

pub async fn save_checkpoint_from_draft(
    dir: PathBuf,
    draft: CheckpointDraft,
) -> anyhow::Result<Checkpoint> {
    tokio::task::spawn_blocking(move || -> anyhow::Result<Checkpoint> {
        std::fs::create_dir_all(&dir)?;
        let id = Uuid::new_v4().to_string();
        let title = checkpoint_title(&draft);
        let content = build_checkpoint_markdown(&draft);
        let path = dir.join(format!("{id}.md"));
        std::fs::write(path, &content)?;
        Ok(Checkpoint {
            id,
            title,
            session_id: draft.session_id,
            cwd: draft.cwd,
            command_kind: draft.command_kind,
            command_line: draft.command_line,
            content,
            updated_at: Utc::now(),
        })
    })
    .await?
}

pub fn build_checkpoint_markdown(draft: &CheckpointDraft) -> String {
    let title = checkpoint_title(draft);
    let goal = clean_optional(draft.goal.as_deref()).unwrap_or("尚未填寫");
    let summary = clean_optional(draft.summary.as_deref()).unwrap_or("尚未整理");
    let next_step = clean_optional(draft.next_step.as_deref()).unwrap_or("回來時先看 terminal tail");
    let tail = trim_tail(&draft.terminal_tail, DEFAULT_TAIL_BYTES);
    format!(
        "# {title}\n\n\
         ## Resume Card\n\n\
         - Session: `{session_id}`\n\
         - Kind: `{kind}`\n\
         - Command: `{command}`\n\
         - CWD: `{cwd}`\n\
         - Saved: `{saved}`\n\n\
         ## Goal\n\n\
         {goal}\n\n\
         ## What Happened\n\n\
         {summary}\n\n\
         ## Next Step\n\n\
         {next_step}\n\n\
         ## Terminal Tail\n\n\
         ```text\n{tail}\n```\n",
        title = title,
        session_id = draft.session_id,
        kind = draft.command_kind.as_str(),
        command = draft.command_line,
        cwd = draft.cwd,
        saved = Utc::now().to_rfc3339(),
        goal = goal,
        summary = summary,
        next_step = next_step,
        tail = tail.trim_end(),
    )
}

fn checkpoint_title(draft: &CheckpointDraft) -> String {
    clean_optional(draft.title.as_deref())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{} checkpoint", draft.command_kind.as_str()))
}

fn clean_optional(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn trim_tail(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut start = text.len().saturating_sub(max_bytes);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    format!("...[truncated]\n{}", &text[start..])
}

pub fn list_checkpoints_blocking(dir: &PathBuf) -> Result<Vec<CheckpointSummary>, String> {
    let mut out = Vec::new();
    let read = match std::fs::read_dir(dir) {
        Ok(r) => r,
        Err(_) => return Ok(out),
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let Ok(checkpoint) = read_checkpoint_blocking(&path, &id) else {
            continue;
        };
        let preview = checkpoint
            .content
            .lines()
            .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
            .take(4)
            .collect::<Vec<_>>()
            .join("\n");
        out.push(CheckpointSummary {
            id: checkpoint.id,
            title: checkpoint.title,
            session_id: checkpoint.session_id,
            cwd: checkpoint.cwd,
            command_kind: checkpoint.command_kind,
            updated_at: checkpoint.updated_at,
            preview,
        });
    }
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(out)
}

pub fn read_checkpoint_blocking(path: &PathBuf, id: &str) -> Result<Checkpoint, String> {
    let content = std::fs::read_to_string(path).map_err(|e| format!("read checkpoint: {e}"))?;
    let title = content
        .lines()
        .find_map(|line| line.strip_prefix("# ").map(str::trim))
        .unwrap_or("Checkpoint")
        .to_string();
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let updated_at = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| {
            DateTime::<Utc>::from_timestamp(d.as_secs() as i64, 0).unwrap_or_else(Utc::now)
        })
        .unwrap_or_else(Utc::now);
    let session_id = read_resume_value(&content, "Session").unwrap_or_default();
    let cwd = read_resume_value(&content, "CWD").unwrap_or_default();
    let command_line = read_resume_value(&content, "Command").unwrap_or_default();
    let command_kind = match read_resume_value(&content, "Kind").as_deref() {
        Some("ssh") => CommandKind::Ssh,
        Some("claude") => CommandKind::Claude,
        Some("codex") => CommandKind::Codex,
        Some("bash") => CommandKind::Bash,
        _ => CommandKind::Custom,
    };
    Ok(Checkpoint {
        id: id.to_string(),
        title,
        session_id,
        cwd,
        command_kind,
        command_line,
        content,
        updated_at,
    })
}

fn read_resume_value(content: &str, key: &str) -> Option<String> {
    let prefix = format!("- {key}: `");
    content.lines().find_map(|line| {
        let rest = line.strip_prefix(&prefix)?;
        let end = rest.find('`')?;
        Some(rest[..end].to_string())
    })
}

fn sanitize_id(id: &str) -> String {
    id.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pty::CommandKind;

    #[test]
    fn builds_checkpoint_markdown_with_resume_fields() {
        let draft = CheckpointDraft {
            session_id: "session-1".into(),
            title: Some("修 tippi terminal 管理".into()),
            cwd: "/tmp/tippi".into(),
            command_line: "codex".into(),
            command_kind: CommandKind::Codex,
            goal: Some("讓 Tippi 記住 terminal 工作".into()),
            summary: Some("已經完成 session 分類。".into()),
            next_step: Some("補 checkpoint UI。".into()),
            terminal_tail: "cargo test\nok\n".into(),
        };

        let markdown = build_checkpoint_markdown(&draft);

        assert!(markdown.contains("# 修 tippi terminal 管理"));
        assert!(markdown.contains("- Session: `session-1`"));
        assert!(markdown.contains("- Kind: `codex`"));
        assert!(markdown.contains("讓 Tippi 記住 terminal 工作"));
        assert!(markdown.contains("補 checkpoint UI。"));
        assert!(markdown.contains("```text\ncargo test\nok\n```"));
    }
}
