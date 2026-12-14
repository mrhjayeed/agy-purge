use crate::paths::AntigravityPaths;
use crate::proto;
use crate::scanner::{
    collect_advisory_warnings, file_contains_target_bytes, AdvisoryWarning, PurgePlan,
};
use crate::sqlite;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize)]
pub struct AuditReport {
    pub residual_files: Vec<PathBuf>,
    pub advisory_warnings: Vec<AdvisoryWarning>,
    pub backup_removed: bool,
    pub retained_backup_path: Option<PathBuf>,
}

/// Post-purge verification audit (Rust equivalent of `grep -ria` across `~/.gemini/`
/// and `~/.config/Antigravity*/User/workspaceStorage/`).
///
/// Excludes the temporary DB backup (until deleted) and advisory-only `GEMINI.md` /
/// `globalStorage/state.vscdb`, which are reported separately under `advisory_warnings`.
pub fn verify_purge(
    plan: &PurgePlan,
    paths: &AntigravityPaths,
    backup_path: Option<&Path>,
    keep_backup: bool,
) -> AuditReport {
    let mut residual_files = Vec::new();
    let path_bytes = plan.target.path_str.as_bytes();
    let uri_bytes = plan.target.file_uri.as_bytes();

    // 1. Scan `~/.gemini/`
    if paths.gemini_dir.is_dir() {
        for entry in WalkDir::new(&paths.gemini_dir)
            .follow_links(false)
            .into_iter()
            .flatten()
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();

            // Skip advisory global instructions file (reported separately).
            if p == paths.global_instructions {
                continue;
            }

            // Skip our own temporary backup file during verification.
            if let Some(bak) = backup_path {
                if p == bak {
                    continue;
                }
            }

            // Skip any previous `*.bak.*` snapshots that aren't live storage.
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.contains(".db.bak") {
                    continue;
                }
            }

            // Verify `conversation_summaries.db` and `agyhub_summaries_proto.pb` semantically
            // below so preserved entries belonging to *other* workspaces mentioning this path
            // don't trigger false-positive byte-scan warnings.
            if p == paths.summaries_db || p == paths.hub_summaries_proto {
                continue;
            }

            // Skip artifacts explicitly owned by a different workspace (e.g. another project's
            // conversation transcript that merely mentioned this path).
            if belongs_to_other_workspace(p, paths, &plan.db_matches.other_workspace_ids) {
                continue;
            }

            if file_contains_target_bytes(p, path_bytes, uri_bytes) {
                residual_files.push(p.to_path_buf());
            }
        }
    }

    // 1b. Semantic verification of `conversation_summaries.db`
    if paths.summaries_db.is_file() {
        if let Ok(post_db) = sqlite::find_matches_with_seeds(
            &paths.summaries_db,
            &plan.target.path_str,
            &plan.target.file_uri,
            &plan.target.basename,
            &plan.target.keywords,
            &plan.orphan_uuids,
        ) {
            let remaining_summaries = post_db.conversations.len();
            if remaining_summaries > 0
                || !post_db.fts_rowids.is_empty()
                || post_db.parent_links_count > 0
            {
                residual_files.push(paths.summaries_db.clone());
            }
        }
    }

    // 1c. Semantic verification of `agyhub_summaries_proto.pb`
    if paths.hub_summaries_proto.is_file() {
        if let Ok(remaining) = proto::count_matching_entries(
            &paths.hub_summaries_proto,
            &plan.all_uuids,
            &plan.db_matches.other_workspace_ids,
            &plan.target.path_str,
            &plan.target.file_uri,
        ) {
            if remaining > 0 {
                residual_files.push(paths.hub_summaries_proto.clone());
            }
        }
    }

    // 2. Scan `~/.config/Antigravity*/User/workspaceStorage/`
    for ws_root in paths.workspace_storage_dirs() {
        for entry in WalkDir::new(&ws_root)
            .follow_links(false)
            .into_iter()
            .flatten()
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            if file_contains_target_bytes(p, path_bytes, uri_bytes) {
                residual_files.push(p.to_path_buf());
            }
        }
    }

    residual_files.sort();
    let advisory_warnings = collect_advisory_warnings(paths, &plan.target);

    // Automatically delete the temporary DB backup ONLY if verification found zero residuals
    // and the user did not ask for `--keep-backup`.
    let mut backup_removed = false;
    let mut retained_backup_path = None;

    if let Some(bak) = backup_path {
        if residual_files.is_empty() && !keep_backup {
            if fs::remove_file(bak).is_ok() {
                backup_removed = true;
            } else {
                retained_backup_path = Some(bak.to_path_buf());
            }
        } else {
            retained_backup_path = Some(bak.to_path_buf());
        }
    }

    AuditReport {
        residual_files,
        advisory_warnings,
        backup_removed,
        retained_backup_path,
    }
}

fn belongs_to_other_workspace(
    file: &Path,
    paths: &AntigravityPaths,
    other_ids: &std::collections::BTreeSet<String>,
) -> bool {
    if other_ids.is_empty() {
        return false;
    }

    if let Ok(rel) = file.strip_prefix(&paths.brain_dir) {
        if let Some(first) = rel.components().next() {
            if let Some(uuid) = first.as_os_str().to_str() {
                if other_ids.contains(uuid) {
                    return true;
                }
            }
        }
    }

    if let Ok(rel) = file.strip_prefix(&paths.annotations_dir) {
        if let Some(stem) = rel.file_stem().and_then(|s| s.to_str()) {
            if other_ids.contains(stem) {
                return true;
            }
        }
    }

    if let Ok(rel) = file.strip_prefix(&paths.conversations_dir) {
        if let Some(fname) = rel.file_name().and_then(|s| s.to_str()) {
            for suffix in [".db-wal", ".db-shm", ".db", ".pb"] {
                if let Some(stem) = fname.strip_suffix(suffix) {
                    if other_ids.contains(stem) {
                        return true;
                    }
                }
            }
        }
    }

    false
}
