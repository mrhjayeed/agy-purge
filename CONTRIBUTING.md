# Contributing to `agy-purge`

Thank you for your interest in contributing to `agy-purge`!

## Development Setup

- **Rust toolchain**: Rust `1.80+` (`rustup`, `cargo`, `rustfmt`, `clippy`).
- **OS**: Linux (no external `libsqlite3-dev` package required — `rusqlite` builds SQLite with FTS5 from bundled sources).

```bash
git clone https://github.com/mrhjayeed/agy-purge.git
cd agy-purge
cargo test
```

## Code Quality Checks

Before opening a pull request, make sure all checks pass cleanly:

```bash
sh -n scripts/install.sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

## Architecture Notes

See [AGENTS.md](AGENTS.md) for the full module map and non-negotiable safety invariants. Key highlights:

- `src/paths.rs` isolates OS-specific path discovery (`AntigravityPaths`) so future macOS/Windows support can be added without modifying scanning, SQLite, or execution logic.
- `src/proto.rs` implements a zero-dependency wire-level Protobuf pruner for `agyhub_summaries_proto.pb` that preserves surviving workspaces bit-for-bit.
- `src/safety.rs` enforces dual lexical/canonical protected-directory guardrails and boundary-safe text/binary matching. Any changes to matching logic must include regression tests preventing prefix collisions (`acme-prototype` vs `acme-prototype-v2`), same-basename collisions (`/projects/app` vs `/work/app`), and cross-workspace subagent leaks.
- Integration tests in `tests/integration_purge.rs` run against hermetic temporary directories via `AGY_PURGE_HOME`, `AGY_PURGE_GEMINI_DIR`, and `AGY_PURGE_CONFIG_DIR` — never against a developer's real `~/.gemini/`.

## Pull Requests

1. Fork the repository and create a descriptive feature or fix branch.
2. Add or update unit/integration tests covering your changes.
3. Keep commits focused and clear.
4. Open a pull request describing the motivation and verification performed.
