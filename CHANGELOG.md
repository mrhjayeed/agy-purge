# Changelog

All notable changes to `agy-purge` will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-14

### Added
- Initial Linux release of `agy-purge`.
- Single-command purge of project directory + `~/.gemini/antigravity/` (`brain/`, `annotations/`, `conversations/`, `conversation_summaries.db`, `agyhub_summaries_proto.pb`), `~/.gemini/config/projects/<uuid>.json`, `~/.gemini/logs/*.log`, and `~/.config/Antigravity*/User/workspaceStorage/`.
- `agy-purge list` subcommand and bare interactive fuzzy project picker (`dialoguer`).
- Full-path workspace isolation (protects sibling prefix collisions like `acme-prototype` vs `acme-prototype-v2` and same-basename workspaces like `/projects/app` vs `/work/app`, requiring `<parent>/<basename>` confirmation when duplicate basenames exist).
- Opt-in repeatable `-k/--keyword` matching that respects workspace ownership (`other_workspace_ids`).
- Transitive child subagent cleanup via `conversation_parents` and `conversation_summaries.parent_conversation_id`, plus binary/protobuf orphan sweep.
- Bundled SQLite 3 (FTS5) transactional purging, `VACUUM`, Online Backup API snapshotting, automatic rollback on error, and semantic post-purge verification audit.
- Zero-dependency wire-level Protobuf pruner (`src/proto.rs`) for `agyhub_summaries_proto.pb` preserving unrelated workspaces bit-for-bit.
- `/proc` process guard blocking execution while `agy` or Antigravity IDE is active (`--force` to override).
- Protected-directory guardrails, Git dirty/unpushed warnings, `--dry-run`, `--keep-dir`, `--keep-backup`, `--yes`, and `--json` output mode.
- Advisory-only warnings for `~/.gemini/GEMINI.md` and `globalStorage/state.vscdb`.
