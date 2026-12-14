mod audit;
mod cli;
mod executor;
mod paths;
mod process;
mod proto;
mod safety;
mod scanner;
mod sqlite;
mod ui;

use anyhow::Result;
use clap::Parser;
use cli::{Cli, Commands};
use paths::AntigravityPaths;
use serde::Serialize;
use std::process::ExitCode;

#[derive(Serialize)]
struct JsonPurgeOutput<'a> {
    dry_run: bool,
    plan: &'a scanner::PurgePlan,
    execution: Option<&'a executor::ExecutionReport>,
    audit: Option<&'a audit::AuditReport>,
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    let paths = AntigravityPaths::discover()?;

    // Subcommand: `agy-purge list`
    if let Some(Commands::List { json }) = cli.command {
        let projects = scanner::discover_projects(&paths)?;
        if json || cli.json {
            println!("{}", serde_json::to_string_pretty(&projects)?);
        } else {
            ui::print_project_list(&projects);
        }
        return Ok(ExitCode::SUCCESS);
    }

    // Resolve target either from CLI arg or interactive fuzzy picker.
    let raw_target = match cli.target {
        Some(t) => t,
        None => {
            let projects = scanner::discover_projects(&paths)?;
            match ui::select_project_interactive(&projects)? {
                Some(selected) => selected,
                None => return Ok(ExitCode::from(2)),
            }
        }
    };

    // Guard against running Antigravity processes before modifying DB/files.
    if !cli.dry_run && !cli.force {
        let running = process::find_running_antigravity_processes();
        if !running.is_empty() {
            ui::print_running_processes_error(&running);
            return Ok(ExitCode::from(1));
        }
    }

    let target_spec = scanner::resolve_target(&raw_target, &cli.keywords, &paths)?;
    let plan = scanner::build_purge_plan(target_spec, cli.keep_dir, &paths)?;

    if cli.dry_run {
        if cli.json {
            let out = JsonPurgeOutput {
                dry_run: true,
                plan: &plan,
                execution: None,
                audit: None,
            };
            println!("{}", serde_json::to_string_pretty(&out)?);
        } else {
            ui::print_purge_plan(&plan, true);
        }
        return Ok(ExitCode::SUCCESS);
    }

    if plan.is_empty() {
        if cli.json {
            let out = JsonPurgeOutput {
                dry_run: false,
                plan: &plan,
                execution: None,
                audit: None,
            };
            println!("{}", serde_json::to_string_pretty(&out)?);
        } else {
            println!("Nothing to purge for '{}'.", plan.target.path_str);
            if !plan.advisory_warnings.is_empty() {
                ui::print_purge_plan(&plan, false);
            }
        }
        return Ok(ExitCode::SUCCESS);
    }

    if !cli.json {
        ui::print_purge_plan(&plan, false);
    }

    if !cli.yes && !ui::confirm_purge(&plan)? {
        eprintln!("Aborted. No changes were made.");
        return Ok(ExitCode::from(2));
    }

    let exec_report = executor::execute_plan(&plan, &paths, cli.verbose)?;
    let audit_report = audit::verify_purge(
        &plan,
        &paths,
        exec_report.backup_path.as_deref(),
        cli.keep_backup,
    );

    if cli.json {
        let out = JsonPurgeOutput {
            dry_run: false,
            plan: &plan,
            execution: Some(&exec_report),
            audit: Some(&audit_report),
        };
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        ui::print_final_report(&exec_report, &audit_report);
    }

    if !audit_report.residual_files.is_empty() {
        return Ok(ExitCode::from(1));
    }

    Ok(ExitCode::SUCCESS)
}
