use anyhow::{Context, Result};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// All Linux storage locations managed or inspected by `agy-purge`.
///
/// Kept in a dedicated module so macOS/Windows support can be introduced later
/// without touching scanner, SQLite, or executor logic.
#[derive(Debug, Clone)]
pub struct AntigravityPaths {
    pub home_dir: PathBuf,
    pub gemini_dir: PathBuf,
    pub antigravity_dir: PathBuf,
    pub brain_dir: PathBuf,
    pub annotations_dir: PathBuf,
    pub conversations_dir: PathBuf,
    pub summaries_db: PathBuf,
    pub hub_summaries_proto: PathBuf,
    pub project_configs_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub global_instructions: PathBuf,
    pub config_root: PathBuf,
}

impl AntigravityPaths {
    /// Discover paths from the current Linux environment, with optional test overrides:
    /// - `AGY_PURGE_HOME`
    /// - `AGY_PURGE_GEMINI_DIR`
    /// - `AGY_PURGE_CONFIG_DIR`
    pub fn discover() -> Result<Self> {
        let home_dir = env::var_os("AGY_PURGE_HOME")
            .or_else(|| env::var_os("HOME"))
            .map(PathBuf::from)
            .context("Could not determine home directory ($HOME is unset)")?;

        let gemini_dir = env::var_os("AGY_PURGE_GEMINI_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| home_dir.join(".gemini"));

        let config_root = env::var_os("AGY_PURGE_CONFIG_DIR")
            .map(PathBuf::from)
            .or_else(|| env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
            .unwrap_or_else(|| home_dir.join(".config"));

        Ok(Self::from_roots(home_dir, gemini_dir, config_root))
    }

    pub fn from_roots(home_dir: PathBuf, gemini_dir: PathBuf, config_root: PathBuf) -> Self {
        let antigravity_dir = gemini_dir.join("antigravity");
        let brain_dir = antigravity_dir.join("brain");
        let annotations_dir = antigravity_dir.join("annotations");
        let conversations_dir = antigravity_dir.join("conversations");
        let summaries_db = antigravity_dir.join("conversation_summaries.db");
        let hub_summaries_proto = antigravity_dir.join("agyhub_summaries_proto.pb");
        let project_configs_dir = gemini_dir.join("config").join("projects");
        let logs_dir = gemini_dir.join("logs");
        let global_instructions = gemini_dir.join("GEMINI.md");

        Self {
            home_dir,
            gemini_dir,
            antigravity_dir,
            brain_dir,
            annotations_dir,
            conversations_dir,
            summaries_db,
            hub_summaries_proto,
            project_configs_dir,
            logs_dir,
            global_instructions,
            config_root,
        }
    }

    /// Find all `~/.config/Antigravity*` directories on Linux.
    pub fn antigravity_config_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        let Ok(entries) = fs::read_dir(&self.config_root) else {
            return dirs;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name.starts_with("Antigravity") {
                    dirs.push(path);
                }
            }
        }
        dirs.sort();
        dirs
    }

    /// Find all `~/.config/Antigravity*/User/workspaceStorage` directories.
    pub fn workspace_storage_dirs(&self) -> Vec<PathBuf> {
        self.antigravity_config_dirs()
            .into_iter()
            .map(|d| d.join("User").join("workspaceStorage"))
            .filter(|d| d.is_dir())
            .collect()
    }

    /// Find all `~/.config/Antigravity*/User/globalStorage/state.vscdb` files.
    pub fn global_storage_dbs(&self) -> Vec<PathBuf> {
        self.antigravity_config_dirs()
            .into_iter()
            .map(|d| d.join("User").join("globalStorage").join("state.vscdb"))
            .filter(|f| f.is_file())
            .collect()
    }

    /// Find all `*.json` project registry files under `~/.gemini/config/projects/`.
    pub fn project_config_files(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let Ok(entries) = fs::read_dir(&self.project_configs_dir) else {
            return files;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("json") {
                files.push(path);
            }
        }
        files.sort();
        files
    }

    /// Find all `*.log` files under `~/.gemini/logs/`.
    pub fn log_files(&self) -> Vec<PathBuf> {
        let mut logs = Vec::new();
        let Ok(entries) = fs::read_dir(&self.logs_dir) else {
            return logs;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("log") {
                logs.push(path);
            }
        }
        logs.sort();
        logs
    }

    /// Compute the canonicalized path if it exists on disk, otherwise lexically normalize it.
    pub fn normalize_path(path: &Path) -> PathBuf {
        if let Ok(canon) = fs::canonicalize(path) {
            return canon;
        }
        let abs = if path.is_absolute() {
            path.to_path_buf()
        } else {
            env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("/"))
                .join(path)
        };
        lexical_clean(&abs)
    }
}

/// Lexically normalize `.` and `..` without touching the filesystem (needed when the
/// target directory was already deleted from disk, leaving only Antigravity state behind).
pub fn lexical_clean(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from("/")
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexical_clean_resolves_dots_and_trailing_slashes() {
        assert_eq!(
            lexical_clean(Path::new("/home/user/projects/../projects/./proj/")),
            PathBuf::from("/home/user/projects/proj")
        );
        assert_eq!(lexical_clean(Path::new("/")), PathBuf::from("/"));
    }
}
