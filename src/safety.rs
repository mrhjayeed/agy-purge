use crate::paths::{lexical_clean, AntigravityPaths};
use anyhow::{bail, Result};
use serde::Serialize;
use std::path::Path;
use std::process::Command;
use url::Url;

#[derive(Debug, Clone, Serialize)]
pub struct GitSafetyInfo {
    pub is_git_repo: bool,
    pub dirty_files: usize,
    pub unpushed_commits: usize,
}

/// Validate that a directory is safe to delete. Unconditionally refuses root,
/// home, `~/.gemini`, `~/.config`, system directories, and any ancestor of `$HOME`
/// or `~/.gemini`.
pub fn validate_deletable_dir(target: &Path, paths: &AntigravityPaths) -> Result<()> {
    let clean = lexical_clean(target);
    let home = lexical_clean(&paths.home_dir);
    let gemini = lexical_clean(&paths.gemini_dir);
    let config = lexical_clean(&paths.config_root);

    let forbidden_exact: &[&str] = &[
        "/", "/bin", "/boot", "/dev", "/etc", "/home", "/lib", "/lib64", "/media", "/mnt", "/opt",
        "/proc", "/root", "/run", "/sbin", "/srv", "/sys", "/tmp", "/usr", "/var",
    ];

    if let Some(s) = clean.to_str() {
        if forbidden_exact.contains(&s) {
            bail!(
                "Refusing to delete protected system directory: {}",
                clean.display()
            );
        }
    }

    if clean == home || home.starts_with(&clean) {
        bail!(
            "Refusing to delete home directory or an ancestor of $HOME: {}",
            clean.display()
        );
    }

    if clean == gemini || gemini.starts_with(&clean) || clean.starts_with(&gemini) {
        bail!(
            "Refusing to delete Antigravity/Gemini storage directory directly: {}",
            clean.display()
        );
    }

    if clean == config || config.starts_with(&clean) {
        bail!(
            "Refusing to delete XDG config directory or an ancestor: {}",
            clean.display()
        );
    }

    Ok(())
}

/// Inspect a target directory for uncommitted git changes or unpushed commits so the
/// preview can surface a clear warning before confirmation.
pub fn check_git_status(target: &Path) -> GitSafetyInfo {
    if !target.join(".git").exists() {
        return GitSafetyInfo {
            is_git_repo: false,
            dirty_files: 0,
            unpushed_commits: 0,
        };
    }

    let dirty_files = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(target)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count()
        })
        .unwrap_or(0);

    let unpushed_commits = Command::new("git")
        .args(["rev-list", "@{u}..HEAD", "--count"])
        .current_dir(target)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim()
                .parse::<usize>()
                .ok()
        })
        .unwrap_or(0);

    GitSafetyInfo {
        is_git_repo: true,
        dirty_files,
        unpushed_commits,
    }
}

/// Convert a filesystem path to its canonical `file://` URI string (without trailing slash).
pub fn path_to_file_uri(path: &Path) -> String {
    Url::from_file_path(path)
        .map(|u| u.to_string().trim_end_matches('/').to_string())
        .unwrap_or_else(|_| format!("file://{}", path.to_string_lossy().trim_end_matches('/')))
}

/// Convert a `file://` URI (possibly percent-encoded) back to a normalized path string.
pub fn file_uri_to_path_string(uri: &str) -> Option<String> {
    let trimmed = uri.trim().trim_end_matches('/');
    if let Ok(parsed) = Url::parse(trimmed) {
        if parsed.scheme() == "file" {
            if let Ok(path) = parsed.to_file_path() {
                return Some(lexical_clean(&path).to_string_lossy().into_owned());
            }
        }
    }
    if let Some(rest) = trimmed.strip_prefix("file://") {
        return Some(
            lexical_clean(Path::new(rest))
                .to_string_lossy()
                .into_owned(),
        );
    }
    None
}

/// Check whether `haystack` contains `needle` respecting path boundaries so that
/// `/home/user/projects/app` matches `/home/user/projects/app` and `/home/user/projects/app/src/main.rs`
/// (and quoted/JSON/flag occurrences like `--add-dir=/home/user/projects/app`),
/// but does NOT match `/home/user/projects/app-v2` or `/home/user/projects/my-app`.
pub fn contains_path_boundary(haystack: &str, needle: &str) -> bool {
    let needle = needle.trim_end_matches('/');
    if needle.is_empty() {
        return false;
    }

    let bytes = haystack.as_bytes();
    let nlen = needle.len();
    let mut start = 0;

    while let Some(rel_idx) = haystack[start..].find(needle) {
        let idx = start + rel_idx;
        let end = idx + nlen;

        let left_ok = if idx == 0 {
            true
        } else {
            is_left_path_boundary(bytes[idx - 1])
        };

        let right_ok = if end == bytes.len() {
            true
        } else {
            is_right_path_boundary(bytes[end])
        };

        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }

    false
}

/// Check whether `haystack` contains a path byte slice respecting path boundaries.
/// Used for binary/protobuf file scanning (`grep -ria` equivalent).
pub fn contains_bytes_path_boundary(haystack: &[u8], needle: &[u8]) -> bool {
    let needle = trim_trailing_slash_bytes(needle);
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }

    let nlen = needle.len();
    let first = needle[0];
    let mut i = 0;
    let limit = haystack.len() - nlen;

    while i <= limit {
        if haystack[i] == first && &haystack[i..i + nlen] == needle {
            let left_ok = i == 0
                || is_left_path_boundary(haystack[i - 1])
                || is_protobuf_length_prefix(haystack, i);
            let right_ok = i + nlen == haystack.len() || is_right_path_boundary(haystack[i + nlen]);
            if left_ok && right_ok {
                return true;
            }
        }
        i += 1;
    }

    false
}

/// Detect protobuf wire-type 2 (length-delimited) field header immediately preceding `idx`:
/// `[tag (wire_type == 2)] [1-or-2-byte varint length] <string starts at idx>`.
fn is_protobuf_length_prefix(haystack: &[u8], idx: usize) -> bool {
    if idx >= 2 && (haystack[idx - 2] & 0x07) == 2 && (haystack[idx - 1] & 0x80) == 0 {
        return true;
    }
    if idx >= 3
        && (haystack[idx - 3] & 0x07) == 2
        && (haystack[idx - 2] & 0x80) != 0
        && (haystack[idx - 1] & 0x80) == 0
    {
        return true;
    }
    false
}

fn trim_trailing_slash_bytes(mut b: &[u8]) -> &[u8] {
    while b.last() == Some(&b'/') {
        b = &b[..b.len() - 1];
    }
    b
}

fn is_left_path_boundary(b: u8) -> bool {
    // Control bytes, high bytes (protobuf varint continuation), whitespace, quotes,
    // and common CLI/JSON/URI delimiters.
    !(0x20..0x80).contains(&b)
        || matches!(
            b,
            b' ' | b'"' | b'\'' | b'=' | b':' | b',' | b'[' | b'{' | b'(' | b'<' | b';' | b'/'
        )
}

fn is_right_path_boundary(b: u8) -> bool {
    // Allow `/` (subpaths inside the workspace), control bytes (protobuf delimiters),
    // high bytes, whitespace, quotes, JSON delimiters, etc. Reject alphanumeric, `-`, `_`, `.`.
    !(0x20..0x80).contains(&b)
        || matches!(
            b,
            b'/' | b' '
                | b'"'
                | b'\''
                | b','
                | b']'
                | b'}'
                | b')'
                | b'>'
                | b';'
                | b'?'
                | b'#'
                | b'&'
                | b'\\'
        )
}

/// Check if a workspace URI/path string refers to the exact target path (or a subpath inside it).
pub fn workspace_uri_matches(candidate: &str, target_path: &str, target_uri: &str) -> bool {
    let target_path = target_path.trim_end_matches('/');
    let target_uri = target_uri.trim_end_matches('/');

    if let Some(decoded) = file_uri_to_path_string(candidate) {
        let decoded = decoded.trim_end_matches('/');
        if decoded == target_path || decoded.starts_with(&format!("{target_path}/")) {
            return true;
        }
    }

    contains_path_boundary(candidate, target_path) || contains_path_boundary(candidate, target_uri)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn path_boundary_rejects_sibling_prefix() {
        let target = "/home/user/projects/acme-prototype";
        assert!(contains_path_boundary(
            "--add-dir=/home/user/projects/acme-prototype",
            target
        ));
        assert!(contains_path_boundary(
            "file:///home/user/projects/acme-prototype/src/app.tsx",
            target
        ));
        assert!(contains_path_boundary(
            "[\"file:///home/user/projects/acme-prototype\"]",
            target
        ));
        assert!(!contains_path_boundary(
            "file:///home/user/projects/acme-prototype-v2",
            target
        ));
        assert!(!contains_path_boundary(
            "--add-dir=/home/user/projects/acme-prototype_backup",
            target
        ));
    }

    #[test]
    fn bytes_boundary_matches_protobuf_delimited_paths() {
        let target = b"/home/user/projects/acme-prototype";
        let pb_hit = b"\x0a\x22/home/user/projects/acme-prototype\x12\x04test";
        let pb_sibling = b"\x0a\x25/home/user/projects/acme-prototype-v2\x12\x04test";
        assert!(contains_bytes_path_boundary(pb_hit, target));
        assert!(!contains_bytes_path_boundary(pb_sibling, target));
    }

    #[test]
    fn refuses_dangerous_directories() {
        let paths = AntigravityPaths::from_roots(
            PathBuf::from("/home/user"),
            PathBuf::from("/home/user/.gemini"),
            PathBuf::from("/home/user/.config"),
        );
        assert!(validate_deletable_dir(Path::new("/"), &paths).is_err());
        assert!(validate_deletable_dir(Path::new("/home"), &paths).is_err());
        assert!(validate_deletable_dir(Path::new("/home/user"), &paths).is_err());
        assert!(validate_deletable_dir(Path::new("/home/user/.gemini"), &paths).is_err());
        assert!(
            validate_deletable_dir(Path::new("/home/user/.gemini/antigravity"), &paths).is_err()
        );
        assert!(validate_deletable_dir(Path::new("/home/user/.config"), &paths).is_err());
        assert!(
            validate_deletable_dir(Path::new("/home/user/projects/acme-prototype"), &paths).is_ok()
        );
    }

    #[test]
    fn file_uri_handles_spaces() {
        let p = Path::new("/home/user/My Project");
        let uri = path_to_file_uri(p);
        assert_eq!(uri, "file:///home/user/My%20Project");
        assert_eq!(
            file_uri_to_path_string(&uri).as_deref(),
            Some("/home/user/My Project")
        );
        assert!(workspace_uri_matches(
            "file:///home/user/My%20Project",
            "/home/user/My Project",
            &uri
        ));
    }
}
