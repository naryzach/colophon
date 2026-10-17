//! The recently-opened projects list, kept in the user's config folder.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recent {
    pub path: String,
    pub title: String,
}

fn file() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    }?;
    Some(base.join("Colophon").join("recent.json"))
}

pub fn list() -> Vec<Recent> {
    let Some(f) = file() else { return vec![] };
    let list: Vec<Recent> = std::fs::read_to_string(f).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    // Forget projects that were moved or deleted.
    list.into_iter().filter(|r| Path::new(&r.path).join("book.json").is_file()).collect()
}

pub fn record(path: &Path, title: &str) {
    if cfg!(test) {
        return;
    }
    let Some(f) = file() else { return };
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = path.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let mut list = list();
    list.retain(|r| r.path != path);
    list.insert(0, Recent { path, title: title.to_string() });
    list.truncate(10);
    if let Some(dir) = f.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(f, serde_json::to_string_pretty(&list).unwrap_or_default());
}
