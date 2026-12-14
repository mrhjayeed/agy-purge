---
name: release
description: >-
  Cut and verify a tagged GitHub Release for agy-purge. Use when the user asks to
  prepare, tag, or publish a new version or release (e.g., v0.1.1, v0.2.0) of agy-purge.
---

# Release Runbook (`agy-purge`)

Follow these steps in order when cutting a new `vX.Y.Z` release:

1. **Version & Changelog Sync**
   - Update `version = "X.Y.Z"` in `Cargo.toml`.
   - Move items under `## [Unreleased]` in `CHANGELOG.md` into `## [X.Y.Z] - YYYY-MM-DD`.

2. **Pre-Release Verification Gates**
   Run all checks and confirm zero warnings/errors:
   ```bash
   sh -n scripts/install.sh
   cargo fmt --all -- --check
   cargo clippy --all-targets -- -D warnings
   cargo test --all-targets
   cargo build --release
   ```

3. **Commit, Annotated Tag & Push**
   ```bash
   git add Cargo.toml Cargo.lock CHANGELOG.md
   git commit -m "chore(release): vX.Y.Z"
   git tag -a vX.Y.Z -m "Release vX.Y.Z"
   git push origin main vX.Y.Z
   ```

4. **Verify GitHub Actions Release Assets**
   - Watch `.github/workflows/release.yml` via `gh run list --workflow=release.yml` and `gh run watch <run-id> --exit-status`.
   - Verify `gh release view vX.Y.Z` lists all three assets:
     - `agy-purge-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz`
     - `agy-purge-vX.Y.Z-aarch64-unknown-linux-gnu.tar.gz`
     - `SHA256SUMS`
