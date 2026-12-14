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
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Architecture Notes

- `src/paths.rs` isolates OS-specific path discovery (`AntigravityPaths`) so future macOS/Windows support can be added without modifying scanning, SQLite, or execution logic.
- `src/safety.rs` enforces path-boundary matching and protected-directory guardrails. Any changes to matching logic must include regression tests preventing prefix collisions (e.g. `foo` vs `foo-v2`).
- Integration tests in `tests/integration_purge.rs` run against hermetic temporary directories via `AGY_PURGE_HOME`, `AGY_PURGE_GEMINI_DIR`, and `AGY_PURGE_CONFIG_DIR` — never against a developer's real `~/.gemini/`.

## Pull Requests

1. Fork the repository and create a descriptive feature or fix branch.
2. Add or update unit/integration tests covering your changes.
3. Keep commits focused and clear.
4. Open a pull request describing the motivation and verification performed.
