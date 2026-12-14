# Changelog

All notable changes to `agy-purge` will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.1] - 2026-12-15

### Fixed
- **Symlinked `$HOME` protection**: `validate_deletable_dir` now compares both lexical and canonicalized paths for `$HOME`, `~/.gemini`, `~/.config`, and system directories (including `/var/home`), closing a bypass on immutable Linux distros (e.g. Fedora Atomic/Silverblue).
- **Cross-workspace subagent isolation**: `other_workspace_ids` now propagates transitively through `conversation_parents` and `parent_conversation_id` so subagents spawned by other workspaces (with empty `workspace_uris`) are never swept as orphans or matched by `--keyword`.
- **Orphan UUID SQLite feedback pass**: Disk-discovered orphan UUIDs are now fed back into SQLite matching so leftover `conversations_fts` chunks, `conversation_parents` links, and child subagent artifacts from partially UI-deleted conversations are also purged.
- **64 KiB chunk-boundary false positive**: `file_contains_target_bytes` now defers end-of-chunk boundary checks until lookahead bytes or true EOF, preventing prefix collisions (e.g. `acme-prototype-v2`) split across a 64 KiB read boundary.
- **Cross-workspace `--keyword` log scrubbing**: `--keyword` no longer scrubs `--add-dir=` log lines explicitly pointing solely to other workspaces, and `--add-dir=` parsing now strips trailing JSON delimiters.
- **UTF-8 char-boundary safety**: Eliminated multi-byte UTF-8 slice panics in process cmdline truncation and Unicode project-name boundary scanning.
- **Empty/whitespace `--keyword` handling**: Blank `-k ""` / `-k "   "` flags are trimmed and ignored instead of matching every line in `GEMINI.md` and logs.
- **Backup uniqueness & installer checksum hardening**: Added millisecond + PID suffixes to SQLite backups and hardened POSIX `sh` `SHA256SUMS` verification in `scripts/install.sh`.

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
