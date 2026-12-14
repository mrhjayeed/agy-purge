use crate::paths::AntigravityPaths;
use crate::scanner::{line_matches_target, PurgePlan};
use crate::sqlite::{self, DbPurgeStats};
use anyhow::{Context, Result};
use chrono::Local;
use serde::Serialize;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct ExecutionReport {
    pub backup_path: Option<PathBuf>,
    pub brain_dirs_removed: usize,
    pub annotation_files_removed: usize,
    pub conversation_files_removed: usize,
    pub db_stats: DbPurgeStats,
    pub logs_scrubbed: usize,
    pub log_lines_removed: usize,
    pub workspace_storage_removed: usize,
    pub project_dir_removed: bool,
}

/// Execute a validated `PurgePlan` in safe, recoverable order:
/// 1. Snapshot `conversation_summaries.db` via SQLite Online Backup API
/// 2. Remove per-conversation artifacts (`brain/`, `annotations/`, `conversations/`)
/// 3. Purge SQLite index rows + `VACUUM` (restoring backup automatically on failure)
/// 4. Atomically scrub matching lines from `~/.gemini/logs/*.log`
/// 5. Remove matching `~/.config/Antigravity*/User/workspaceStorage/<hash>/` directories
/// 6. Remove target project directory on disk (unless `--keep-dir`)
pub fn execute_plan(
    plan: &PurgePlan,
    paths: &AntigravityPaths,
    verbose: bool,
) -> Result<ExecutionReport> {
    let mut report = ExecutionReport {
        backup_path: None,
        brain_dirs_removed: 0,
        annotation_files_removed: 0,
        conversation_files_removed: 0,
        db_stats: DbPurgeStats::default(),
        logs_scrubbed: 0,
        log_lines_removed: 0,
        workspace_storage_removed: 0,
        project_dir_removed: false,
    };

    // Step 1: Backup SQLite DB if it exists and will be touched.
    let will_touch_db = plan.db_matches.db_exists
        && (!plan.db_matches.matched_ids.is_empty() || !plan.db_matches.fts_rowids.is_empty());
    if will_touch_db {
        let ts = Local::now().format("%Y%m%d-%H%M%S");
        let backup_path = paths
            .antigravity_dir
            .join(format!("conversation_summaries.db.bak.{ts}"));
        sqlite::backup_database(&paths.summaries_db, &backup_path)?;
        if verbose {
            eprintln!("[verbose] Created SQLite backup: {}", backup_path.display());
        }
        report.backup_path = Some(backup_path);
    }

    // Step 2: Remove per-conversation artifacts.
    for brain_dir in &plan.brain_dirs {
        if brain_dir.exists() {
            fs::remove_dir_all(brain_dir).with_context(|| {
                format!("Failed to remove brain directory {}", brain_dir.display())
            })?;
            report.brain_dirs_removed += 1;
            if verbose {
                eprintln!("[verbose] Removed {}", brain_dir.display());
            }
        }
    }

    for ann in &plan.annotation_files {
        if ann.exists() {
            fs::remove_file(ann)
                .with_context(|| format!("Failed to remove annotation {}", ann.display()))?;
            report.annotation_files_removed += 1;
            if verbose {
                eprintln!("[verbose] Removed {}", ann.display());
            }
        }
    }

    for conv in &plan.conversation_files {
        if conv.exists() {
            fs::remove_file(conv).with_context(|| {
                format!("Failed to remove conversation file {}", conv.display())
            })?;
            report.conversation_files_removed += 1;
            if verbose {
                eprintln!("[verbose] Removed {}", conv.display());
            }
        }
    }

    // Step 3: Purge SQLite DB (rollback from backup if anything fails).
    if will_touch_db {
        match sqlite::purge_database(
            &paths.summaries_db,
            &plan.db_matches.matched_ids,
            &plan.db_matches.fts_rowids,
        ) {
            Ok(stats) => {
                if verbose {
                    eprintln!(
                        "[verbose] SQLite purged: {} FTS, {} parent links, {} summaries (vacuumed={})",
                        stats.fts_deleted,
                        stats.parents_deleted,
                        stats.summaries_deleted,
                        stats.vacuumed
                    );
                }
                report.db_stats = stats;
            }
            Err(err) => {
                if let Some(ref bak) = report.backup_path {
                    let _ = sqlite::restore_database(bak, &paths.summaries_db);
                }
                return Err(err).context(
                    "SQLite purge failed; restored original conversation_summaries.db from backup",
                );
            }
        }
    }

    // Step 4: Atomically scrub matching lines from `~/.gemini/logs/*.log`.
    for scrub in &plan.log_scrubs {
        let removed = scrub_log_file(&scrub.path, plan)?;
        if removed > 0 {
            report.logs_scrubbed += 1;
            report.log_lines_removed += removed;
            if verbose {
                eprintln!(
                    "[verbose] Scrubbed {removed} line(s) from {}",
                    scrub.path.display()
                );
            }
        }
    }

    // Step 5: Remove matching `workspaceStorage/<hash>/` directories.
    for ws_dir in &plan.workspace_storage_dirs {
        if ws_dir.exists() {
            fs::remove_dir_all(ws_dir).with_context(|| {
                format!("Failed to remove workspaceStorage dir {}", ws_dir.display())
            })?;
            report.workspace_storage_removed += 1;
            if verbose {
                eprintln!("[verbose] Removed {}", ws_dir.display());
            }
        }
    }

    // Step 6: Remove target project directory on disk.
    if plan.project_dir.will_delete && plan.project_dir.path.exists() {
        fs::remove_dir_all(&plan.project_dir.path).with_context(|| {
            format!(
                "Failed to delete project directory {}",
                plan.project_dir.path.display()
            )
        })?;
        report.project_dir_removed = true;
        if verbose {
            eprintln!(
                "[verbose] Deleted project directory {}",
                plan.project_dir.path.display()
            );
        }
    }

    Ok(report)
}

fn scrub_log_file(log_path: &Path, plan: &PurgePlan) -> Result<usize> {
    let orig_meta = fs::metadata(log_path)?;
    let input =
        File::open(log_path).with_context(|| format!("Failed to open {}", log_path.display()))?;
    let reader = BufReader::new(input);

    let tmp_name = format!(
        ".{}.agy-purge.tmp.{}",
        log_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("log"),
        std::process::id()
    );
    let tmp_path = log_path
        .parent()
        .unwrap_or_else(|| Path::new("/tmp"))
        .join(tmp_name);

    let out_file = File::create(&tmp_path)
        .with_context(|| format!("Failed to create temp log file {}", tmp_path.display()))?;
    let mut writer = BufWriter::new(out_file);

    let mut removed = 0usize;
    for line_res in reader.lines() {
        let line = line_res?;
        if line_matches_target(&line, &plan.target, &plan.all_uuids) {
            removed += 1;
        } else {
            writeln!(writer, "{line}")?;
        }
    }
    writer.flush()?;
    drop(writer);

    let _ = fs::set_permissions(&tmp_path, orig_meta.permissions());
    fs::rename(&tmp_path, log_path).with_context(|| {
        let _ = fs::remove_file(&tmp_path);
        format!("Failed to replace log file {}", log_path.display())
    })?;

    Ok(removed)
}
