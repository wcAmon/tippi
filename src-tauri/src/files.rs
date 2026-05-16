use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_secs: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct FsListArgs {
    pub path: String,
    /// If true, show entries starting with '.'.
    pub show_hidden: Option<bool>,
}

pub async fn fs_list_inner(args: FsListArgs) -> Result<Vec<FileEntry>, String> {
    let path = expand_path(&args.path);
    let show_hidden = args.show_hidden.unwrap_or(false);
    tokio::task::spawn_blocking(move || -> Result<Vec<FileEntry>, String> {
        let read = std::fs::read_dir(&path).map_err(|e| format!("read_dir {}: {e}", path.display()))?;
        let mut out = Vec::new();
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !show_hidden && name.starts_with('.') {
                continue;
            }
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            let modified_secs = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64);
            out.push(FileEntry {
                name,
                path: entry.path().to_string_lossy().to_string(),
                is_dir: meta.is_dir(),
                size: meta.len(),
                modified_secs,
            });
        }
        // Folders first, then by name.
        out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fs_list(
    _state: State<'_, Arc<AppState>>,
    args: FsListArgs,
) -> Result<Vec<FileEntry>, String> {
    fs_list_inner(args).await
}

#[derive(Debug, Deserialize)]
pub struct FsReadArgs {
    pub path: String,
    pub max_bytes: Option<usize>,
}

pub async fn fs_read_text_inner(args: FsReadArgs) -> Result<String, String> {
    let max = args.max_bytes.unwrap_or(256 * 1024);
    let path = expand_path(&args.path);
    tokio::task::spawn_blocking(move || -> Result<String, String> {
        let bytes = std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
        let slice = if bytes.len() > max { &bytes[..max] } else { &bytes[..] };
        Ok(String::from_utf8_lossy(slice).to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fs_read_text(
    _state: State<'_, Arc<AppState>>,
    args: FsReadArgs,
) -> Result<String, String> {
    fs_read_text_inner(args).await
}

#[derive(Debug, Deserialize)]
pub struct FsWriteArgs {
    pub path: String,
    pub content: String,
}

pub async fn fs_write_text_inner(args: FsWriteArgs) -> Result<(), String> {
    let path = expand_path(&args.path);
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        std::fs::write(&path, args.content).map_err(|e| format!("write {}: {e}", path.display()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn fs_write_text(
    _state: State<'_, Arc<AppState>>,
    args: FsWriteArgs,
) -> Result<(), String> {
    fs_write_text_inner(args).await
}

pub fn fs_home_inner() -> String {
    dirs::home_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "/".to_string())
}

#[tauri::command]
pub async fn fs_home() -> Result<String, String> {
    Ok(fs_home_inner())
}

fn expand_path(s: &str) -> PathBuf {
    if let Some(stripped) = s.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(stripped);
        }
    }
    if s == "~" {
        if let Some(home) = dirs::home_dir() {
            return home;
        }
    }
    PathBuf::from(s)
}

pub fn within(root: &Path, candidate: &Path) -> bool {
    candidate.starts_with(root)
}
