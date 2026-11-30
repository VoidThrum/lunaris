---
name: lunaris-build-test
description: Use when building, testing, packaging or running any part of PhoLink, or when a build fails on alsa, pkg-config, FFmpeg, PipeWire, Qt, moc or NASM.
---

# Build and test

```bash
export CARGO_TARGET_DIR=~/.cache/pholink-target PKG_CONFIG_PATH=~/.cache/lunaris-ffmpeg/lib/pkgconfig QMAKE=/usr/bin/qmake6
```

| Part | Command |
|---|---|
| agent | `cargo test --locked -p agent --features static-ffmpeg --lib --no-run`, then run the test program isolated (below) |
| a shell's fork racers | the test program with `--include-ignored fork_racers`, alone; with a cgroup: in `systemd-run --user --scope -p Delegate=yes`, `PHOLINK_TEST_CGROUP=1` |
| common, updater, approval-channel | `cargo test --locked -p common -p updater -p approval-channel` |
| window | `cargo test --locked -p approval-helper` |
| page | `agent/tests/page/run.sh`; in a browser with made-up computers `agent/tests/session/races.mjs` (part of `run.sh` there) |
| the window | `approval-helper/tests/run.sh` (made-up agent) |
| a real session | `agent/tests/session/run.sh <release pholink>` |
| Windows, as far as it goes here | `cargo check --locked -p approval-channel --target x86_64-pc-windows-msvc` |
| package | `bash scripts/packaging/linux/make-deb.sh $CARGO_TARGET_DIR <out> ~/.cache/lunaris-ffmpeg` |
| package in a clean system | `docker run --rm -v <out>:/dist:ro -v $PWD/scripts/packaging/linux/smoke-deb.sh:/s:ro ubuntu:24.04 bash /s /dist` |
| CodeGraph hook | `python3 .claude/hooks/test_codegraph_gate.py` |

## Isolation

A real Lunaris may run on this computer, and `/dev/uinput` is writable: an agent whose XTest fails would move the real mouse. Unit tests: `env -i PATH="$PATH" HOME=<temp> XDG_RUNTIME_DIR=<temp> LUNARIS_TEST_NO_LOCAL_INPUT=1 CARGO_MANIFEST_DIR=<agent>`, cwd `agent/`. Anything that runs: `bwrap` with `/dev/null` over `/dev/uinput` and its own HOME. Socket paths are limited to 107 bytes: short folders. Browser: `dev-chrome` only.

## Missing libraries

`scripts/packaging/linux/build-packages.sh` is the list; installing needs sudo, give the user the command. FFmpeg 8: `bash scripts/packaging/build-ffmpeg-static.sh ~/.cache/lunaris-ffmpeg`.

## Reporting

What cannot be built here is "not verified": all Windows code of the agent. Keep failures visible.
