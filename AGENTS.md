# AGENTS.md

Guidance for AI coding agents and contributors working in the `agy-purge` repository.

## Project Overview

`agy-purge` is a Linux-first, single-binary Rust CLI (MSRV `1.80`, Edition `2021`) that cleanly purges a Google Antigravity project directory and all residual local Antigravity state in one command—without affecting any other workspaces.

It bundles SQLite 3 (with FTS5 and Online Backup API via `rusqlite`) and uses a zero-dependency Protobuf wire pruner, so end users need zero runtime dependencies.

## Architecture & Module Map

| File | Responsibility |
|---|---|
| `src/main.rs` | Entrypoint, dispatch (`list` vs interactive picker vs purge), exit codes (`0` ok/dry-run, `1` error/active process/residuals, `2` user abort) |
| `src/cli.rs` | `clap` CLI definition, subcommands, and flags |
| `src/paths.rs` | All Linux path resolution (`AntigravityPaths`) with env overrides (`AGY_PURGE_HOME`, `AGY_PURGE_GEMINI_DIR`, `AGY_PURGE_CONFIG_DIR`) |
| `src/process.rs` | `/proc` scanner detecting active `agy`, Antigravity IDE, and language-server processes |
| `src/safety.rs` | Protected-directory guardrails, Git dirty/unpushed checks, `file://` URI conversion, boundary-safe text & Protobuf binary matching |
| `src/sqlite.rs` | Dynamic schema introspection, workspace discovery, ownership-aware matching across `conversation_summaries`, `conversations_fts`, `conversation_parents`, Online Backup API, transactional `DELETE` + `VACUUM` |
| `src/proto.rs` | Zero-dependency wire-level Protobuf pruner for `~/.gemini/antigravity/agyhub_summaries_proto.pb` |
| `src/scanner.rs` | Project discovery, target resolution, orphan sweep, project registry JSON inspection, and immutable `PurgePlan` construction |
| `src/executor.rs` | Deterministic purge execution: SQLite backup → artifacts → SQLite TX+VACUUM → hub protobuf prune → atomic log scrub → `workspaceStorage` → project registry configs → project directory |
| `src/audit.rs` | Post-purge verification (semantic SQLite + Protobuf checks + binary scan of `~/.gemini/` and `workspaceStorage/`) and conditional backup cleanup |
| `src/ui.rs` | Terminal formatting, `dialoguer` fuzzy picker, typed confirmation prompts, and summary reports |
| `tests/integration_purge.rs` | Hermetic end-to-end CLI tests against temporary directories |

## Non-Negotiable Safety Invariants

Preserve these invariants in every change:

1. **Full-Path Workspace Isolation**: Never match workspaces, FTS rows, project configs, logs, or artifacts by bare folder basename alone. Two workspaces can share the exact same folder name (e.g. `/home/user/projects/app` and `/home/user/work/app`); purging one must never modify the other.
2. **Transitive `other_workspace_ids` Isolation**: Conversations owned by a different workspace in `conversation_summaries.db`—and all of their descendant subagents via `conversation_parents` / `parent_conversation_id` (which often have empty `workspace_uris`)—must inherit `other_workspace_ids` *before* preview-path, `--keyword`, or disk orphan sweeps run. Never let `--keyword` scrub `--add-dir=` log lines pointing solely to other workspaces.
3. **Orphan-UUID SQLite Feedback**: Disk-discovered `orphan_uuids` must be fed back into `sqlite::find_matches_with_seeds` (and `purge_database` must receive `all_uuids`) so leftover `conversations_fts` chunks, `conversation_parents` edges, and child subagents of partially UI-deleted conversations are also purged.
4. **Advisory-Only User/IDE Files**: Never auto-edit `~/.gemini/GEMINI.md` or `~/.config/Antigravity*/User/globalStorage/state.vscdb`. Report references as advisory warnings only.
5. **Dual Lexical + Canonical Directory Guardrails**: `safety::validate_deletable_dir` must compare both lexical and `fs::canonicalize` variants of the target, `$HOME`, `~/.gemini`, `~/.config`, and system directories (including `/var/home`) so symlinked `$HOME` layouts cannot bypass protection.
6. **Streaming Chunk & UTF-8 Boundary Safety**: Streaming byte scanners must defer end-of-buffer matches (`!is_eof`) across chunk boundaries so split prefix collisions (e.g. `acme-prototype` + `-v2` across a 64 KiB boundary) never false-positive. String scanners and output truncation must always advance/slice on UTF-8 `char` boundaries (`char::len_utf8` / `.chars()`), never raw `idx + 1` or `&s[..N]`.
7. **Transactional & Recoverable Mutations**: Always snapshot `conversation_summaries.db` via SQLite's Online Backup API (with millisecond + PID uniqueness) before mutating, use parameterized queries inside an `IMMEDIATE` transaction followed by `VACUUM`, restore from backup on error, and auto-delete the backup only after a clean audit (unless `--keep-backup`). Use atomic temp-file + rename for logs, project JSON trims, and `agyhub_summaries_proto.pb`.
8. **Hermetic Tests Only**: Tests must NEVER read or write the host user's real `~/.gemini/` or `~/.config/`. Always use `tempfile::TempDir` with `AGY_PURGE_HOME`, `AGY_PURGE_GEMINI_DIR`, and `AGY_PURGE_CONFIG_DIR`.
9. **OS Isolation**: Keep OS-specific paths inside `src/paths.rs` and Linux `/proc` inspection inside `src/process.rs` so future macOS/Windows support requires minimal changes elsewhere.

## Commands & Verification

Always run all four checks before finishing any code change:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo build --release
```

### Compatibility & Dependencies

- Respect **MSRV `1.80`** (`rust-version = "1.80"` in `Cargo.toml`); `clippy` enforces `incompatible_msrv`.
- Keep dependencies minimal and pure-Rust/bundled (no system `libsqlite3-dev` requirement).
- Commit `Cargo.lock` (binary crate reproducibility).

## Testing Expectations

When fixing a bug or adding a cleanup target:
- Add unit tests alongside the module for boundary/parsing edge cases.
- Add or extend an end-to-end integration test in `tests/integration_purge.rs` verifying both:
  - the target artifact is cleanly removed (and passes post-purge audit), and
  - sibling prefix-collision projects (`acme-prototype-v2`), same-basename projects (`/work/same-name-project`), and unrelated projects mentioning the target path remain 100% untouched.

## CI/CD & Releases

- `.github/workflows/ci.yml` runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` on pushes to `main` and pull requests.
- `.github/workflows/release.yml` builds stripped Linux `x86_64` and `aarch64` tarballs + `SHA256SUMS` on `v*` git tags for `scripts/install.sh`.
