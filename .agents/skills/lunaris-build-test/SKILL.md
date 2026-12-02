---
name: lunaris-build-test
description: >-
  Use when building, testing, packaging, or running any part of PhoLink, or
  when a build fails on ALSA, pkg-config, FFmpeg, PipeWire, Qt, moc, or NASM.
---

# Build and test

Set these environment variables before running Cargo/build commands:

```bash
export CARGO_TARGET_DIR=~/.cache/pholink-target PKG_CONFIG_PATH=~/.cache/lunaris-ffmpeg/lib/pkgconfig QMAKE=/usr/bin/qmake6
```

## Commands by component

| Part | Command |
|---|---|
| `agent` | `cargo test --locked -p agent --features static-ffmpeg --lib --no-run`, then run the test binary isolated (see Isolation below) |
| Shell fork racers | Run the agent test binary with `--include-ignored fork_racers` alone; with a cgroup: inside `systemd-run --user --scope -p Delegate=yes` with `PHOLINK_TEST_CGROUP=1` |
| `common`, `updater`, `approval-channel` | `cargo test --locked -p common -p updater -p approval-channel` |
| `approval-helper` (window) | `cargo test --locked -p approval-helper` |
| Browser page unit/race tests | `agent/tests/page/run.sh`; in a browser with mock computers: `agent/tests/session/races.mjs` (part of `agent/tests/session/run.sh`) |
| Approval window E2E | `approval-helper/tests/run.sh` (mock agent) |
| Full session E2E | `agent/tests/session/run.sh <release pholink>` |
| Windows check (as far as Linux allows) | `cargo check --locked -p approval-channel --target x86_64-pc-windows-msvc` |
| Linux `.deb` package | `bash scripts/packaging/linux/make-deb.sh $CARGO_TARGET_DIR <out> ~/.cache/lunaris-ffmpeg` |
| `.deb` smoke test in clean container | `docker run --rm -v <out>:/dist:ro -v $PWD/scripts/packaging/linux/smoke-deb.sh:/s:ro ubuntu:24.04 bash /s /dist` |
| Claude CodeGraph hook tests | `python3 .claude/hooks/test_codegraph_gate.py` |

## Isolation (mandatory)

A real Lunaris/PhoLink instance may be running on this computer, and `/dev/uinput` is writable: an agent whose XTest fails could move the real mouse.

- **Unit tests**: run with `env -i PATH="$PATH" HOME=<temp> XDG_RUNTIME_DIR=<temp> LUNARIS_TEST_NO_LOCAL_INPUT=1 CARGO_MANIFEST_DIR=<agent>` from working directory `agent/`.
- **Running binaries**: wrap in `bwrap` with `/dev/null` bound over `/dev/uinput` and an isolated `HOME`.
- **Unix socket path limit**: 107 bytes maximum — use short temporary directory paths.
- **Browser tests**: use `dev-chrome` only.

## Missing libraries

- System packages list: `scripts/packaging/linux/build-packages.sh` (installing requires `sudo` — provide the command to the user).
- Static FFmpeg 8: `bash scripts/packaging/build-ffmpeg-static.sh ~/.cache/lunaris-ffmpeg`.

## Reporting

Anything that cannot be built on this machine (all Windows-only code in `agent`) must be explicitly reported as "not verified". Keep all failures visible.
