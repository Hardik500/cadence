# Cadence – notes for agents

Personal synced-lyrics desktop app (Tauri 2 + Rust). Owner: Hardik.
Read README.md, docs/ARCHITECTURE.md and docs/DEVELOPING.md first.

- Product rules: $0 to run, minimal Apple-like UI, no extra features. Keep it
  public-ready: providers stay behind the traits in `cadence-core::provider`,
  endpoints and keys stay in `Settings`, Shazam stays behind the `shazam` feature.
- Repo is GPL-3.0-or-later because `crates/cadence-shazam` derives from SongRec.
- WSL dev box: `source ~/.local/share/cadence-sysroot/env.sh` before cargo;
  the Tauri app can't build for Linux there, cross-build for Windows with
  `cargo zigbuild --target x86_64-pc-windows-gnu` (see docs/DEVELOPING.md).
- Verify: `cargo fmt --all --check`, `cargo clippy --workspace --exclude cadence-app --all-targets -- -D warnings`,
  `cargo test`, `cd app && npm run build`.
- Don't hammer Shazam's free endpoint in tests: it rate-limits at ~20 req/min.
