use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct StartupWorkspace {
    pub root: String,
    pub source: String,
}

pub async fn workspace_startup_inner() -> Result<Option<StartupWorkspace>, String> {
    let args = std::env::args().collect::<Vec<_>>();
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    Ok(startup_workspace_from_args(&args, &cwd).map(|root| StartupWorkspace {
        root: root.to_string_lossy().to_string(),
        source: "cli".into(),
    }))
}

#[tauri::command]
pub async fn workspace_startup() -> Result<Option<StartupWorkspace>, String> {
    workspace_startup_inner().await
}

fn startup_workspace_from_args(args: &[String], cwd: &Path) -> Option<PathBuf> {
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--workspace" || arg == "-w" {
            return iter.next().and_then(|value| resolve_workspace(value, cwd));
        }
        if let Some(value) = arg.strip_prefix("--workspace=") {
            return resolve_workspace(value, cwd);
        }
        if arg.starts_with('-') {
            continue;
        }
        return resolve_workspace(arg, cwd);
    }
    None
}

fn resolve_workspace(value: &str, cwd: &Path) -> Option<PathBuf> {
    let expanded = expand_path(value);
    let path = if expanded.is_absolute() {
        expanded
    } else {
        cwd.join(expanded)
    };
    let canonical = path.canonicalize().ok()?;
    if canonical.is_dir() {
        Some(canonical)
    } else if canonical.is_file() {
        canonical.parent().map(Path::to_path_buf)
    } else {
        None
    }
}

fn expand_path(value: &str) -> PathBuf {
    if value == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from(value));
    }
    if let Some(stripped) = value.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(stripped);
        }
    }
    PathBuf::from(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(value: &str) -> String {
        value.to_string()
    }

    #[test]
    fn parses_first_positional_workspace_arg() {
        let cwd = std::env::current_dir().unwrap();
        let args = vec![s("tippi"), s(".")];
        assert_eq!(startup_workspace_from_args(&args, &cwd), Some(cwd));
    }

    #[test]
    fn parses_workspace_flag() {
        let cwd = std::env::current_dir().unwrap();
        let args = vec![s("tippi"), s("--workspace"), s(".")];
        assert_eq!(startup_workspace_from_args(&args, &cwd), Some(cwd));
    }

    #[test]
    fn parses_workspace_equals_flag() {
        let cwd = std::env::current_dir().unwrap();
        let args = vec![s("tippi"), s("--workspace=.")];
        assert_eq!(startup_workspace_from_args(&args, &cwd), Some(cwd));
    }

    #[test]
    fn ignores_unknown_flags_before_workspace() {
        let cwd = std::env::current_dir().unwrap();
        let args = vec![s("tippi"), s("--verbose"), s(".")];
        assert_eq!(startup_workspace_from_args(&args, &cwd), Some(cwd));
    }
}
