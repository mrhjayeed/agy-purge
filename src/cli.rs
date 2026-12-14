use clap::{Parser, Subcommand};

#[derive(Parser, Debug, Clone)]
#[command(
    name = "agy-purge",
    version,
    about = "Purge a Google Antigravity project directory and all residual local state cleanly.",
    long_about = "Cleanly purge a Google Antigravity project — its directory on disk, per-conversation brain/annotations/conversations artifacts, SQLite index entries, launch logs, and Antigravity IDE workspaceStorage — without affecting any other workspaces.\n\nRun without arguments to launch an interactive fuzzy picker of discovered Antigravity projects."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,

    /// Target project directory path or project name (omit to launch interactive picker)
    pub target: Option<String>,

    /// Additional case-insensitive keyword(s) to match in titles, previews, FTS text, and logs (repeatable)
    #[arg(short = 'k', long = "keyword", value_name = "TERM")]
    pub keywords: Vec<String>,

    /// Keep the project directory on disk; purge only Antigravity state and leftovers
    #[arg(long = "keep-dir")]
    pub keep_dir: bool,

    /// Scan and preview everything that would be deleted without making any changes
    #[arg(short = 'n', long = "dry-run")]
    pub dry_run: bool,

    /// Skip interactive confirmation prompts (for scripting/automation)
    #[arg(short = 'y', long = "yes")]
    pub yes: bool,

    /// Proceed even if Antigravity (`agy` or IDE) processes appear to be running
    #[arg(short = 'f', long = "force")]
    pub force: bool,

    /// Retain the timestamped SQLite backup even after post-purge verification succeeds
    #[arg(long = "keep-backup")]
    pub keep_backup: bool,

    /// Output results in structured JSON format
    #[arg(long = "json")]
    pub json: bool,

    /// Print detailed per-file and per-row diagnostics
    #[arg(short = 'v', long = "verbose")]
    pub verbose: bool,
}

#[derive(Subcommand, Debug, Clone)]
pub enum Commands {
    /// List all discovered Antigravity projects and their local state footprint
    List {
        /// Output discovered projects as JSON
        #[arg(long = "json")]
        json: bool,
    },
}
