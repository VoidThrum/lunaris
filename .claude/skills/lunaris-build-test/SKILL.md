---
name: lunaris-build-test
description: Use when building, testing, linting or running any part of Lunaris Mini, or when a build fails on alsa, pkg-config, FFmpeg, PipeWire, Qt, moc, NASM or an unknown cargo package.
---

# Build and test

From the repository root. Cargo package names are not program names: `-p agent` (program `lunaris-agent`), `-p server` (`lunaris-server` when packaged), `-p client-qml` (library of the native viewer), `-p client-desktop` (its program).

| Part | Test | Needs |
|---|---|---|
| common, updater, approval-channel, server | `cargo test --locked -p common -p updater -p approval-channel -p server` | Rust, C compiler |
| one server module | `cargo test --locked -p server --lib host_settings` | |
| web logic | `cd web && node --test tests/*.test.ts` | Node that runs `.ts` (24 does), no `npm ci` |
| web types, lint, bundle | `cd web && npm ci && npm run build && npm run lint` | network for `npm ci` |
| agent | `cargo test --locked -p agent --lib` | system libraries below |
| client-qml, client-desktop, approval-helper | `cargo check --locked -p <name>` | Qt 6 development files; client also the agent's libraries |
| QML screens | `sh client-qml/tests/offscreen/run.sh` | `qmltestrunner` |
| CodeGraph hook | `python3 .claude/hooks/test_codegraph_gate.py` | Python 3 |
| install scripts | `bash -n server/src/install/agent.sh`, then `cargo test --locked -p server --lib install` | |

Web logic: judge by the `fail 0` count and the exit code. Tests marked `todo` still print under "failing tests" and are not failures.

There is no `npm test`. A release server embeds `web/dist`: run `npm run build` first. CI uses `nightly-2026-04-17` (release.yml); packaging scripts build FFmpeg themselves.

## Agent libraries

`scripts/packaging/linux/build-packages.sh` is the authoritative list (Debian, Fedora, Arch). "Package alsa was not found" is `libasound2-dev`; more may follow, so install the whole list. Installing needs sudo: give the user the command, do not run it.

FFmpeg 8 is not in Ubuntu 24.04 / Mint 22. `bash scripts/packaging/build-ffmpeg-static.sh ~/.cache/lunaris-ffmpeg` builds it without sudo (it downloads sources); then `export PKG_CONFIG_PATH=~/.cache/lunaris-ffmpeg/lib/pkgconfig` and add `--features static-ffmpeg` for `-p agent`. Verified on Mint 22.3 with rustc 1.97.1 (agent tests; `cargo check -p client-qml -p approval-helper` with `QMAKE=/usr/bin/qmake6`). A real Lunaris may run on this computer: build with `--no-run`, then run the test program with `env -i PATH="$PATH" HOME=<temp> XDG_RUNTIME_DIR=<temp> LUNARIS_TEST_NO_LOCAL_INPUT=1`, so it has no display, no D-Bus and no real config.

## Reporting

- A part that cannot be built here is "not verified", with the error line. `cargo test -p server` says nothing about the agent.
- Code for another OS does not compile on this machine: name it when touched.
- Keep failures visible: `cargo test ... 2>&1 | grep -E "^test result|FAILED|panicked|^error"`.
