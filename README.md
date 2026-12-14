# agy-purge

[![CI](https://github.com/mrhjayeed/agy-purge/actions/workflows/ci.yml/badge.svg)](https://github.com/mrhjayeed/agy-purge/actions/workflows/ci.yml)
[![Release](https://github.com/mrhjayeed/agy-purge/actions/workflows/release.yml/badge.svg)](https://github.com/mrhjayeed/agy-purge/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**One-command surgical purge for Google Antigravity projects on Linux.**

Deleting a project in the Google Antigravity UI unregisters the active workspace, but leaves behind hidden local state across `~/.gemini/antigravity/`, SQLite full-text indexes, Hub Protobuf caches, `~/.gemini/config/projects/`, CLI launch logs, and IDE `workspaceStorage` folders.

`agy-purge` is a fast, zero-dependency Rust CLI that cleanly wipes a project directory and **all** of its residual Antigravity state in a single command—without touching any of your other workspaces.

---

## Features

- **Single-command complete purge** — deletes the project directory (optional via `--keep-dir`), per-conversation artifacts, SQLite index entries, Hub Protobuf summary cache entries, project registry configs, launch logs, and editor `workspaceStorage`.
- **Interactive fuzzy picker** — run bare `agy-purge` to browse and fuzzy-select any discovered Antigravity workspace.
- **Full-path workspace isolation** — boundary-safe matching ensures purging `acme-prototype` never touches `acme-prototype-v2`, and purging `/home/user/projects/app` never touches `/home/user/work/app` (requiring `<parent>/<basename>` confirmation when duplicate basenames exist).
- **Transitive subagent & orphan cleanup** — follows `conversation_parents` and `parent_conversation_id` links to remove child subagents (while protecting other workspaces' subagents), sweeps `brain/`, `annotations/`, and `conversations/` for orphaned binary/protobuf matches, and feeds orphan UUIDs back into SQLite cleanup.
- **Transactional SQLite + `VACUUM` + Online Backup** — bundles SQLite 3 (with FTS5), snapshots `conversation_summaries.db` via SQLite's Online Backup API before modifying, rolls back automatically on error, compacts freed pages with `VACUUM`, and removes the temporary backup only after a zero-residual semantic audit passes.
- **Active process guard** — inspects `/proc` and refuses to modify live databases while `agy` or Antigravity IDE is running (override with `--force`).
- **Path & Git safety** — checks both lexical and symlink-resolved canonical paths to unconditionally block deleting `/`, `$HOME`, `~/.gemini`, `~/.config`, and system directories (including symlinked `/home` → `/var/home` layouts); warns on uncommitted changes or unpushed commits; requires typing the project name (or `<parent>/<basename>`) before deleting a folder on disk.
- **Advisory-only protection** — never silently edits `~/.gemini/GEMINI.md` or IDE `globalStorage/state.vscdb`; reports exact references instead.

---

## What Gets Cleaned vs. Left Alone

| Target | Location (Linux) | Action |
|---|---|---|
| **Project directory** | `<target-path>` | Deleted by default after preview + typed confirmation (`--keep-dir` preserves it) |
| **Brain directories** | `~/.gemini/antigravity/brain/<uuid>/` | Deleted for all matched & orphan UUIDs |
| **Annotations** | `~/.gemini/antigravity/annotations/<uuid>.pbtxt` | Deleted for all matched & orphan UUIDs |
| **Conversation stores** | `~/.gemini/antigravity/conversations/<uuid>.{db,pb,db-wal,db-shm}` | Deleted for all matched & orphan UUIDs |
| **SQLite index** | `~/.gemini/antigravity/conversation_summaries.db` | Transactional `DELETE` across `conversations_fts`, `conversation_parents`, and `conversation_summaries`, followed by `VACUUM` |
| **Hub summary cache** | `~/.gemini/antigravity/agyhub_summaries_proto.pb` | Wire-level Protobuf pruning of matched conversation entries (other workspaces preserved bit-for-bit) |
| **Project registry** | `~/.gemini/config/projects/<uuid>.json` | Matching project JSON deleted (or workspace entry trimmed atomically for multi-folder projects) |
| **CLI logs** | `~/.gemini/logs/*.log` | Matching lines scrubbed atomically |
| **Editor workspace storage** | `~/.config/Antigravity*/User/workspaceStorage/<hash>/` | Matching hash folders deleted (matched via `workspace.json`) |
| **Global instructions** | `~/.gemini/GEMINI.md` | **Never auto-edited** — line numbers reported as advisory warnings |
| **IDE global state** | `~/.config/Antigravity*/User/globalStorage/state.vscdb` | **Never auto-edited** — reported as advisory warning if referenced |

---

## Installation

### Quick Install Script (Linux `x86_64` / `aarch64`)

```bash
curl -fsSL https://raw.githubusercontent.com/mrhjayeed/agy-purge/main/scripts/install.sh | sh
```

### Install with Cargo

```bash
cargo install --git https://github.com/mrhjayeed/agy-purge
```

### Build from Source

```bash
git clone https://github.com/mrhjayeed/agy-purge.git
cd agy-purge
cargo build --release
install -Dm755 target/release/agy-purge ~/.local/bin/agy-purge
```

---

## Usage

```bash
# 1. Interactive fuzzy picker over all discovered Antigravity projects
agy-purge

# 2. List all tracked Antigravity projects and their state footprint
agy-purge list
agy-purge list --json

# 3. Preview everything that would be removed (safe dry run)
agy-purge --dry-run /home/user/projects/my-project

# 4. Full single-command purge (project directory + all Antigravity state)
agy-purge /home/user/projects/my-project
# or by discovered project name:
agy-purge my-project

# 5. Purge only Antigravity state while keeping the project directory on disk
agy-purge --keep-dir /home/user/projects/my-project

# 6. Include extra case-insensitive keyword(s) for title/preview/FTS/log matching
agy-purge -k "Acme" /home/user/projects/acme-prototype

# 7. Non-interactive automation (keep SQLite backup for manual inspection)
agy-purge --yes --keep-backup /home/user/projects/my-project
```

### All Options

```text
Usage: agy-purge [OPTIONS] [TARGET] [COMMAND]

Commands:
  list  List all discovered Antigravity projects and their local state footprint
  help  Print this message or the help of the given subcommand(s)

Arguments:
  [TARGET]  Target project directory path or project name (omit to launch interactive picker)

Options:
  -k, --keyword <TERM>  Additional case-insensitive keyword(s) to match (repeatable)
      --keep-dir        Keep the project directory on disk; purge only Antigravity state
  -n, --dry-run         Scan and preview everything that would be deleted without making changes
  -y, --yes             Skip interactive confirmation prompts
  -f, --force           Proceed even if Antigravity (`agy` or IDE) processes are running
      --keep-backup     Retain the timestamped SQLite backup even after verification succeeds
      --json            Output results in structured JSON format
  -v, --verbose         Print detailed per-file and per-row diagnostics
  -h, --help            Print help
  -V, --version         Print version
```

---

## Exit Codes

| Code | Meaning |
|---|---|
| `0` | Success (or `--dry-run` completed cleanly) |
| `1` | Error, blocked by active Antigravity processes, safety refusal, or post-purge verification found unexpected residuals |
| `2` | Cancelled/aborted by the user at confirmation or picker prompt |

---

## Development

```bash
sh -n scripts/install.sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines on reporting issues and submitting pull requests.

## License

MIT — see [LICENSE](LICENSE).
