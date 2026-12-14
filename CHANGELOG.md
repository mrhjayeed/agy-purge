# Changelog

All notable changes to `agy-purge` will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-14

### Added
- Initial Linux release of `agy-purge`.
- Single-command purge of project directory + `~/.gemini/antigravity/` (`brain/`, `annotations/`, `conversations/`, `conversation_summaries.db`), `~/.gemini/logs/*.log`, and `~/.config/Antigravity*/User/workspaceStorage/`.
- `agy-purge list` subcommand and bare interactive fuzzy project picker (`dialoguer`).
- Boundary-safe canonical path / `file://` URI matching with opt-in repeatable `-k/--keyword` matching.
- Transitive child subagent cleanup via `conversation_parents` and binary/protobuf orphan sweep.
- Bundled SQLite 3 (FTS5) transactional purging, `VACUUM`, Online Backup API snapshotting, automatic rollback on error, and post-purge verification audit.
- `/proc` process guard blocking execution while `agy` or Antigravity IDE is active (`--force` to override).
- Protected-directory guardrails, Git dirty/unpushed warnings, `--dry-run`, `--keep-dir`, `--keep-backup`, `--yes`, and `--json` output mode.
- Advisory-only warnings for `~/.gemini/GEMINI.md` and `globalStorage/state.vscdb`.
