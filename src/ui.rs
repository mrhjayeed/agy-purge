use crate::audit::AuditReport;
use crate::executor::ExecutionReport;
use crate::process::RunningProcess;
use crate::scanner::{DiscoveredProject, ProjectConfigAction, PurgePlan};
use anyhow::{bail, Result};
use console::{style, Term};
use dialoguer::{Confirm, FuzzySelect, Input};
use std::io::IsTerminal;

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut val = bytes as f64;
    let mut unit = 0;
    while val >= 1024.0 && unit < UNITS.len() - 1 {
        val /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{val:.1} {}", UNITS[unit])
    }
}

pub fn print_project_list(projects: &[DiscoveredProject]) {
    if projects.is_empty() {
        println!(
            "{}",
            style("No Antigravity projects found in local storage.").dim()
        );
        return;
    }

    println!(
        "{} ({} discovered)\n",
        style("Antigravity Projects").bold().cyan(),
        projects.len()
    );

    for p in projects {
        let status = if p.dir_exists {
            style("on disk").green()
        } else {
            style("orphaned").yellow()
        };
        println!("  {}  [{}]", style(&p.name).bold(), status,);
        println!("    Path:          {}", style(&p.path).dim());
        println!(
            "    State:         {} conversation(s), {} project config(s), {} workspaceStorage dir(s), {} log mention(s)",
            p.conversation_count,
            p.project_config_count,
            p.workspace_storage_count,
            p.log_mentions
        );
    }
}

pub fn select_project_interactive(projects: &[DiscoveredProject]) -> Result<Option<String>> {
    if projects.is_empty() {
        println!(
            "{}",
            style("No Antigravity projects found to purge.").yellow()
        );
        return Ok(None);
    }

    if !std::io::stdin().is_terminal() || !Term::stderr().is_term() {
        bail!("No target specified and stdin/stderr is not interactive. Pass a target path or run `agy-purge list`.");
    }

    let items: Vec<String> = projects
        .iter()
        .map(|p| {
            let tag = if p.dir_exists { "on disk" } else { "orphaned" };
            format!(
                "{} ({}) — {} conv, {} ws [{}]",
                p.name, p.path, p.conversation_count, p.workspace_storage_count, tag
            )
        })
        .collect();

    let selection = FuzzySelect::new()
        .with_prompt("Select an Antigravity project to purge (Esc to cancel)")
        .items(&items)
        .default(0)
        .interact_opt()?;

    Ok(selection.map(|idx| projects[idx].path.clone()))
}

pub fn print_running_processes_error(procs: &[RunningProcess]) {
    eprintln!(
        "{} Antigravity appears to be running ({} active process(es)):",
        style("ERROR:").red().bold(),
        procs.len()
    );
    for p in procs {
        let cmd = if p.cmdline.chars().count() > 90 {
            let prefix: String = p.cmdline.chars().take(90).collect();
            format!("{prefix}...")
        } else {
            p.cmdline.clone()
        };
        eprintln!("  PID {:<7} {:<18} {}", p.pid, p.name, style(cmd).dim());
    }
    eprintln!(
        "\nClose Antigravity (`agy` and IDE windows) before purging to prevent SQLite locks or write-backs.\nPass {} to override this check.",
        style("--force").yellow().bold()
    );
}

pub fn print_purge_plan(plan: &PurgePlan, dry_run: bool) {
    if dry_run {
        println!(
            "{}\n",
            style("=== DRY RUN (no files or database rows will be modified) ===")
                .yellow()
                .bold()
        );
    }

    println!("{}", style("Purge Plan").bold().cyan());
    println!(
        "  Target path:       {}",
        style(&plan.target.path_str).bold()
    );
    println!(
        "  Workspace URI:     {}",
        style(&plan.target.file_uri).dim()
    );
    if !plan.target.keywords.is_empty() {
        println!(
            "  Extra keywords:    {}",
            style(plan.target.keywords.join(", ")).yellow()
        );
    }
    println!();

    // 1. Project directory
    if plan.project_dir.will_delete {
        println!(
            "  {} {} ({} files, {})",
            style("[DELETE DIR]").red().bold(),
            plan.project_dir.path.display(),
            plan.project_dir.file_count,
            format_bytes(plan.project_dir.total_bytes)
        );
        if let Some(ref git) = plan.project_dir.git_info {
            if git.is_git_repo && (git.dirty_files > 0 || git.unpushed_commits > 0) {
                println!(
                    "    {} Git repo has {} uncommitted file(s) and {} unpushed commit(s)!",
                    style("WARNING:").yellow().bold(),
                    git.dirty_files,
                    git.unpushed_commits
                );
            }
        }
    } else if plan.project_dir.exists {
        println!(
            "  {} {} (--keep-dir)",
            style("[KEEP DIR]  ").green().bold(),
            plan.project_dir.path.display()
        );
    } else {
        println!(
            "  {} {} (already absent on disk)",
            style("[DIR ABSENT]").dim(),
            plan.project_dir.path.display()
        );
    }

    // 2. Conversations & artifacts
    let db_conv_count = plan.all_uuids.len().saturating_sub(plan.orphan_uuids.len());
    println!("\n  {}", style("Antigravity State:").bold());
    println!(
        "    Matched conversations:  {} ({} from DB, {} orphan on disk)",
        plan.all_uuids.len(),
        db_conv_count,
        plan.orphan_uuids.len()
    );
    for c in &plan.db_matches.conversations {
        let title = c.title.as_deref().unwrap_or("(untitled)");
        println!(
            "      - {}  \"{}\"  {}",
            style(&c.conversation_id).dim(),
            title,
            style(format!("[{}]", c.match_reason)).dim()
        );
    }
    for orphan in &plan.orphan_uuids {
        println!(
            "      - {}  {}",
            style(orphan).dim(),
            style("[orphan artifact match]").yellow()
        );
    }

    println!(
        "    Artifact files:         {} brain dir(s), {} annotation(s), {} conversation file(s) ({})",
        plan.brain_dirs.len(),
        plan.annotation_files.len(),
        plan.conversation_files.len(),
        format_bytes(plan.total_artifact_bytes)
    );
    println!(
        "    SQLite index rows:      {} FTS row(s), {} parent link(s), {} summary row(s) + VACUUM",
        plan.db_matches.fts_rowids.len(),
        plan.db_matches.parent_links_count,
        plan.db_matches.matched_ids.len()
    );
    println!(
        "    Hub summary cache:      {} entry(s) in agyhub_summaries_proto.pb",
        plan.hub_proto_entries
    );
    println!(
        "    Project registry:       {} config file(s) in ~/.gemini/config/projects/",
        plan.project_configs.len()
    );
    for cfg in &plan.project_configs {
        let mode = match cfg.action {
            ProjectConfigAction::DeleteFile => "delete",
            ProjectConfigAction::TrimResources => "trim workspace",
        };
        println!("      - {} ({mode})", style(cfg.path.display()).dim());
    }
    println!(
        "    Editor workspaceStorage: {} folder(s)",
        plan.workspace_storage_dirs.len()
    );
    for ws in &plan.workspace_storage_dirs {
        println!("      - {}", style(ws.display()).dim());
    }

    let total_log_lines: usize = plan.log_scrubs.iter().map(|l| l.matching_lines).sum();
    println!(
        "    Log scrubbing:          {} matching line(s) across {} log file(s)",
        total_log_lines,
        plan.log_scrubs.len()
    );
    for log in &plan.log_scrubs {
        println!(
            "      - {} ({} line(s))",
            style(log.path.display()).dim(),
            log.matching_lines
        );
    }

    // 3. Advisory warnings
    if !plan.advisory_warnings.is_empty() {
        println!(
            "\n  {}",
            style("Advisory Warnings (not auto-edited):")
                .yellow()
                .bold()
        );
        for w in &plan.advisory_warnings {
            println!("    ! {}: {}", style(w.path.display()).yellow(), w.detail);
        }
    }
    println!();
}

/// Ask for user confirmation before executing destructive actions.
/// - When deleting the project directory on disk, requires typing the project basename.
/// - When `--keep-dir` (or directory is already absent), asks a simple y/N confirmation.
pub fn confirm_purge(plan: &PurgePlan) -> Result<bool> {
    if !std::io::stdin().is_terminal() || !Term::stderr().is_term() {
        bail!("Refusing to purge in non-interactive mode without `--yes` (or use `--dry-run`).");
    }

    if plan.project_dir.will_delete {
        let token = if plan.target.basename.is_empty() {
            "purge".to_string()
        } else if plan.has_same_name_sibling {
            // Require `<parent>/<basename>` so a user with both `projects/foo` and `work/foo`
            // explicitly confirms which copy is being deleted.
            let parent = plan
                .target
                .canonical_path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str());
            match parent {
                Some(p) if !p.is_empty() => format!("{p}/{}", plan.target.basename),
                _ => plan.target.path_str.clone(),
            }
        } else {
            plan.target.basename.clone()
        };
        println!(
            "{} This will permanently delete {} and all matched Antigravity state.",
            style("CAUTION:").red().bold(),
            style(plan.project_dir.path.display()).bold()
        );
        let typed: String = Input::new()
            .with_prompt(format!("Type '{token}' to confirm deletion"))
            .allow_empty(true)
            .interact_text()?;
        Ok(typed.trim() == token)
    } else {
        let ok = Confirm::new()
            .with_prompt("Proceed with purging matched Antigravity state?")
            .default(false)
            .interact()?;
        Ok(ok)
    }
}

pub fn print_final_report(exec: &ExecutionReport, audit: &AuditReport) {
    println!("{}", style("Purge Complete").green().bold());
    if exec.project_dir_removed {
        println!("  Project directory:      deleted");
    }
    println!(
        "  Artifacts removed:      {} brain dir(s), {} annotation(s), {} conversation file(s)",
        exec.brain_dirs_removed, exec.annotation_files_removed, exec.conversation_files_removed
    );
    println!(
        "  SQLite index purged:    {} FTS, {} parent link(s), {} summary row(s) (vacuumed: {})",
        exec.db_stats.fts_deleted,
        exec.db_stats.parents_deleted,
        exec.db_stats.summaries_deleted,
        exec.db_stats.vacuumed
    );
    println!(
        "  Hub cache pruned:       {} entry(s)",
        exec.hub_proto_entries_removed
    );
    println!(
        "  Project registry:       {} config file(s) cleaned",
        exec.project_configs_cleaned
    );
    println!(
        "  Logs scrubbed:          {} line(s) across {} file(s)",
        exec.log_lines_removed, exec.logs_scrubbed
    );
    println!(
        "  Editor workspaceStorage: {} folder(s) removed",
        exec.workspace_storage_removed
    );

    println!("\n{}", style("Post-Purge Verification Audit").bold().cyan());
    if audit.residual_files.is_empty() {
        println!(
            "  {} Zero remaining references in ~/.gemini/ and workspaceStorage.",
            style("PASS:").green().bold()
        );
    } else {
        println!(
            "  {} Found {} file(s) still referencing this workspace:",
            style("WARN:").yellow().bold(),
            audit.residual_files.len()
        );
        for f in &audit.residual_files {
            println!("    - {}", f.display());
        }
    }

    if audit.backup_removed {
        println!("  SQLite backup:          verified clean & auto-removed");
    } else if let Some(ref bak) = audit.retained_backup_path {
        println!(
            "  SQLite backup retained: {}",
            style(bak.display()).yellow()
        );
    }

    if !audit.advisory_warnings.is_empty() {
        println!("\n{}", style("Manual Follow-Up Reminders:").yellow().bold());
        for w in &audit.advisory_warnings {
            println!("  ! {}: {}", style(w.path.display()).yellow(), w.detail);
        }
    }
}
