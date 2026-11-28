# Mini 1: cut connectors and RustDesk - Implementation Plan

> **For agentic workers:** execute inline with superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** the agent builds and streams its own screen without any connector or RustDesk code.

**Architecture:** shared helpers move out first; then each hook in the agent core is removed and the directory deleted. The server keeps working until plan 5: it receives empty source lists.

**Tech Stack:** Rust (stable 1.97), static FFmpeg 8.1.

**Spec:** `docs/superpowers/specs/2026-11-29-lunaris-mini-design.md`

Later plans, each written when the one before is done: 2 web listener and access control in the agent; 3 browser session end to end and measurements; 4 web UI, local window, CLI; 5 removal of server and clients; 6 installers and security review.

## Global Constraints

- Build: `PKG_CONFIG_PATH=~/.cache/lunaris-ffmpeg/lib/pkgconfig`, `--locked` (except the step that drops dependencies), `--features static-ffmpeg`, target `~/.cache/lunaris-mini-target`.
- Tests run isolated (a real agent and server run on this computer): `env -i PATH HOME=<temp> LUNARIS_TEST_NO_LOCAL_INPUT=1`, no DISPLAY, WAYLAND_DISPLAY or D-Bus.
- Old config files must still load: unknown keys are ignored.
- Every commit builds. CodeGraph before every edit. No push.

## Review Focus

- A config with `sources` and `rustdesk_port` loads, and saving it keeps every other value.
- A session that names a `source_id` is refused; this computer's own screen is never shown in its place.
- A file session that names a `source_id` is refused; own files are never served in its place.
- A settings change from an older server with `rustdesk_enabled` does not open a port.
- Keys the Linux injector lacks (F13, Pause, volume) still work: `keys.rs` survives.

### Task 1: Baseline

- [ ] Build the agent's tests; run them isolated; write the counts and every failure into `docs/superpowers/plans/baseline.md`.

### Task 2: Move `connector/keys.rs` to `agent/src/keys.rs`

- [ ] `git mv`; `pub mod keys;` in lib.rs; callers (`bridge.rs`, connectors) use `crate::keys`. Build, test, commit.

### Task 3: Core without sources

**Files:** `bridge.rs`, `files.rs`, `lib.rs`, `direct.rs`, `settings.rs`, `pairing.rs`, `cli.rs`; delete `connector/`, `rustdesk.rs`, `rustdesk/`, `bridge_agent.rs`, `proto/`, `connectors/template`, `tests/connector_template.rs`.

- [ ] Tests first, in lib.rs and files.rs:

```rust
assert!(names_source(Some("den-pc")));
assert!(!names_source(Some("")) && !names_source(None));
// files.rs: a source is an error, never this computer's files
assert!(matches!(source_refusal(Some("den-pc")), Some(_)));
assert!(source_refusal(None).is_none());
// pairing.rs: an old config loads
let c: AgentConfig = serde_json::from_str(OLD_WITH_SOURCES_AND_RUSTDESK).unwrap();
assert_eq!(c.direct_port, 8091);
```

- [ ] `SettingsRequest::Change` with a `rustdesk_*` field answers `SETTINGS_INVALID`.
- [ ] `AgentMessage::Sources` still announces addresses and build, with no sources and no connectors (the server's update page reads them).
- [ ] Build, all tests, `cargo test -p server`, commit.

### Task 4: Drop dependencies

- [ ] Remove from `agent/Cargo.toml` what no longer compiles in: prost, protox, prost-build, regex, zstd, xxhash-rust, rsa, aes, aes-gcm, cbc, rusty_enet, ironrdp-*, x509-cert, des, flate2, socket2 where unused. `cargo build` updates the lock; `git diff Cargo.lock` shows only removals. Build, test, commit.

### Task 5: Docs

- [ ] Skills, CLAUDE.md and THIRD-PARTY-NOTICES match what is left. Commit.

### Task 1b: Own identity (user's request, 2026-11-29)

- [x] Program, service, user, folders, sockets, pipe, scheduled task and installer names are `lunaris-mini`; HTTPS port 6868. Test `nothing_is_shared_with_the_original`. The server and clients keep their names: they are deleted in plan 5.
