use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct NoteSummary {
    pub id: String,
    pub title: String,
    pub updated_at: DateTime<Utc>,
    pub size: u64,
    pub preview: String,
}

#[derive(Debug, Serialize)]
pub struct Note {
    pub id: String,
    pub title: String,
    pub content: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct NoteSaveArgs {
    /// If omitted, a new note is created.
    pub id: Option<String>,
    pub title: String,
    pub content: String,
}

pub async fn notes_list_inner(state: &Arc<AppState>) -> Result<Vec<NoteSummary>, String> {
    let dir = state.notes_dir.clone();
    tokio::task::spawn_blocking(move || -> Result<Vec<NoteSummary>, String> {
        let mut out = Vec::new();
        let read = match std::fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => return Ok(out),
        };
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("md") {
                continue;
            }
            let meta = entry.metadata().map_err(|e| e.to_string())?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| {
                    DateTime::<Utc>::from_timestamp(d.as_secs() as i64, 0).unwrap_or_else(Utc::now)
                })
                .unwrap_or_else(Utc::now);
            let content = std::fs::read_to_string(&path).unwrap_or_default();
            let (title, body) = parse_note(&content);
            let preview = body.chars().take(160).collect::<String>();
            let id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            out.push(NoteSummary {
                id,
                title,
                updated_at: modified,
                size: meta.len(),
                preview,
            });
        }
        out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn notes_list(state: State<'_, Arc<AppState>>) -> Result<Vec<NoteSummary>, String> {
    notes_list_inner(&state).await
}

#[derive(Debug, Deserialize)]
pub struct NoteIdArgs {
    pub id: String,
}

pub async fn notes_read_inner(state: &Arc<AppState>, args: NoteIdArgs) -> Result<Note, String> {
    let path = state.notes_dir.join(format!("{}.md", sanitize_id(&args.id)));
    let id = args.id.clone();
    tokio::task::spawn_blocking(move || -> Result<Note, String> {
        let raw = std::fs::read_to_string(&path).map_err(|e| format!("read note: {e}"))?;
        let (title, content) = parse_note(&raw);
        let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| {
                DateTime::<Utc>::from_timestamp(d.as_secs() as i64, 0).unwrap_or_else(Utc::now)
            })
            .unwrap_or_else(Utc::now);
        Ok(Note {
            id,
            title,
            content,
            updated_at: modified,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn notes_read(
    state: State<'_, Arc<AppState>>,
    args: NoteIdArgs,
) -> Result<Note, String> {
    notes_read_inner(&state, args).await
}

pub async fn notes_save_inner(state: &Arc<AppState>, args: NoteSaveArgs) -> Result<Note, String> {
    let id = args.id.unwrap_or_else(|| Uuid::new_v4().to_string());
    let id = sanitize_id(&id);
    let path: PathBuf = state.notes_dir.join(format!("{}.md", id));
    let title = if args.title.trim().is_empty() {
        "Untitled".to_string()
    } else {
        args.title.trim().to_string()
    };
    let payload = format!("# {}\n\n{}\n", title, args.content);
    let path_clone = path.clone();
    let id_clone = id.clone();
    let title_clone = title.clone();
    let content_clone = args.content.clone();
    tokio::task::spawn_blocking(move || -> Result<Note, String> {
        std::fs::write(&path_clone, payload).map_err(|e| e.to_string())?;
        Ok(Note {
            id: id_clone,
            title: title_clone,
            content: content_clone,
            updated_at: Utc::now(),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn notes_save(
    state: State<'_, Arc<AppState>>,
    args: NoteSaveArgs,
) -> Result<Note, String> {
    notes_save_inner(&state, args).await
}

pub async fn notes_delete_inner(state: &Arc<AppState>, args: NoteIdArgs) -> Result<(), String> {
    let path = state.notes_dir.join(format!("{}.md", sanitize_id(&args.id)));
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
pub async fn notes_delete(
    state: State<'_, Arc<AppState>>,
    args: NoteIdArgs,
) -> Result<(), String> {
    notes_delete_inner(&state, args).await
}

fn sanitize_id(id: &str) -> String {
    id.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

/// Parse a markdown note that looks like:
/// ```text
/// # Title here
///
/// Body...
/// ```
fn parse_note(text: &str) -> (String, String) {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or("");
    let title = first.trim_start_matches('#').trim().to_string();
    let body: String = lines.collect::<Vec<_>>().join("\n");
    let body = body.trim_start_matches('\n').to_string();
    (title, body)
}

/// Plain-text search across all notes. Returns matching summaries sorted by recency.
/// Public so the chat tool layer can call it without going through Tauri IPC.
pub fn search_notes_blocking(notes_dir: &PathBuf, query: &str, limit: usize) -> Vec<NoteSummary> {
    let mut hits = Vec::new();
    let query_lc = query.to_lowercase();
    let read = match std::fs::read_dir(notes_dir) {
        Ok(r) => r,
        Err(_) => return hits,
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let content = std::fs::read_to_string(&path).unwrap_or_default();
        if !content.to_lowercase().contains(&query_lc) {
            continue;
        }
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| {
                DateTime::<Utc>::from_timestamp(d.as_secs() as i64, 0).unwrap_or_else(Utc::now)
            })
            .unwrap_or_else(Utc::now);
        let (title, body) = parse_note(&content);
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        // Build a snippet around the match.
        let lower = body.to_lowercase();
        let snippet = match lower.find(&query_lc) {
            Some(idx) => {
                let start = idx.saturating_sub(40);
                let end = (idx + query.len() + 80).min(body.len());
                let mut s = body[start..end].to_string();
                if start > 0 {
                    s.insert_str(0, "…");
                }
                if end < body.len() {
                    s.push('…');
                }
                s
            }
            None => body.chars().take(120).collect(),
        };
        hits.push(NoteSummary {
            id,
            title,
            updated_at: modified,
            size: meta.len(),
            preview: snippet,
        });
    }
    hits.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    hits.truncate(limit);
    hits
}
