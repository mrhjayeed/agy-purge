use serde::Serialize;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub struct RunningProcess {
    pub pid: u32,
    pub name: String,
    pub cmdline: String,
}

/// Scan `/proc` on Linux for running Google Antigravity CLI (`agy`), IDE, or daemon
/// processes that could hold SQLite locks or write back cached conversation data.
pub fn find_running_antigravity_processes() -> Vec<RunningProcess> {
    let my_pid = std::process::id();

    let Ok(proc_entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };

    let mut found = Vec::new();
    for entry in proc_entries.flatten() {
        let Some(pid_str) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        if pid == my_pid {
            continue;
        }

        let proc_dir = entry.path();
        let name = fs::read_to_string(proc_dir.join("comm"))
            .unwrap_or_default()
            .trim()
            .to_string();
        let raw_cmdline = fs::read(proc_dir.join("cmdline")).unwrap_or_default();
        let args: Vec<String> = raw_cmdline
            .split(|&b| b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect();
        let cmdline = args.join(" ");

        if is_antigravity_process(&name, &args, &cmdline) {
            found.push(RunningProcess { pid, name, cmdline });
        }
    }

    found.sort_by_key(|p| p.pid);
    found
}

pub(crate) fn is_antigravity_process(name: &str, args: &[String], cmdline: &str) -> bool {
    let name_lower = name.to_ascii_lowercase();
    let cmd_lower = cmdline.to_ascii_lowercase();

    let argv0_base = args
        .first()
        .and_then(|a| Path::new(a).file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    // Never flag `agy-purge` itself (note: do NOT reject `agy --add-dir=.../agy-purge`).
    if name_lower == "agy-purge" || argv0_base == "agy-purge" {
        return false;
    }

    // Exact comm / argv[0] matches for Antigravity CLI / IDE / language server binaries.
    if matches!(
        name_lower.as_str(),
        "agy" | "antigravity" | "antigravity-ide" | "language_server_linux_x64"
    ) || argv0_base == "agy"
        || argv0_base == "antigravity"
        || argv0_base.starts_with("antigravity-")
    {
        return true;
    }

    // Check cmdline for Antigravity binary paths / daemon paths.
    if cmd_lower.contains("/.gemini/bin/agy")
        || cmd_lower.contains("/.gemini/antigravity/")
        || cmd_lower.contains("/antigravity/antigravity")
        || cmd_lower.contains("/usr/share/antigravity/")
        || cmd_lower.contains("/opt/antigravity/")
    {
        return true;
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_agy_purge_itself() {
        assert!(!is_antigravity_process(
            "agy-purge",
            &["target/debug/agy-purge".into(), "foo".into()],
            "target/debug/agy-purge foo"
        ));
        assert!(!is_antigravity_process(
            "bash",
            &["bash".into(), "-c".into(), "agy-purge list".into()],
            "bash -c agy-purge list"
        ));
    }

    #[test]
    fn detects_agy_and_ide_processes() {
        assert!(is_antigravity_process(
            "agy",
            &["/usr/local/bin/agy".into()],
            "/usr/local/bin/agy"
        ));
        assert!(is_antigravity_process(
            "antigravity",
            &["/usr/share/antigravity/antigravity".into()],
            "/usr/share/antigravity/antigravity --type=renderer"
        ));
        assert!(is_antigravity_process(
            "agy",
            &[
                "/home/user/.gemini/bin/agy".into(),
                "--add-dir=/home/user/projects/agy-purge".into()
            ],
            "/home/user/.gemini/bin/agy --add-dir=/home/user/projects/agy-purge"
        ));
        assert!(is_antigravity_process(
            "language_server",
            &["/home/u/.gemini/antigravity/bin/language_server".into()],
            "/home/u/.gemini/antigravity/bin/language_server --lsp"
        ));
    }

    #[test]
    fn ignores_unrelated_processes() {
        assert!(!is_antigravity_process(
            "vim",
            &["vim".into(), "README.md".into()],
            "vim README.md"
        ));
        assert!(!is_antigravity_process(
            "node",
            &["node".into(), "server.js".into()],
            "node server.js"
        ));
    }
}
