---
name: lunaris-platforms
description: >-
  Use when working on the Windows service, systemd units, login autostart,
  Wayland capture service, uinput rules, config files, the .deb package, the
  NSIS installer, or the GitHub release workflow of PhoLink.
---

# Platforms, services, and packaging

| Target | Runs as | Config directory |
|---|---|---|
| Linux desktop | User service `pholink`, started at login by `/usr/lib/pholink/start-session` (passes the display env) | `~/.config/pholink` |
| Linux headless / no desktop | `pholink-system` (disabled by default), user `pholink`, hardened | `/var/lib/pholink` |
| Linux Wayland capture | `pholink-capture`, `root`, no network, never encodes | none |
| Windows | `PhoLinkService`, a `SYSTEM` child in the console session | `%ProgramData%\PhoLink` |

## Runtime and service rules

- One agent instance per config file (`agent/src/single.rs`).
- Private files: `agent_config.json`, `web_access.json` (devices, password hash), `direct_tls_*.der`, `control.sock` — written with mode `0600` via `write_private`.
- Systemd units enforce `ProtectSystem=strict` and additional hardening: adding a new file path, device, or socket family requires updating the corresponding unit file.
- Windows: `agent/src/win_service.rs` is a port of Sunshine's service — preserve its initialization order; call `secure_data_dir` and `harden_dll_search` first. Trust the helper executable only when loaded from the agent's own folder.
- Wayland capture service: disabled unless the admin enables it (since 0.9.7; `make-deb.sh` `postinst`, verified by `smoke-deb.sh`). Clients are verified via `SO_PEERCRED`, `logind` session, and executable identity; read `docs/linux-capture-service.md` first.
- Replacing the running executable triggers an automatic restart (`updater/src/restart.rs`, `watch_executable`).

## Packaging

- Key files: `stage.sh`, `scripts/packaging/linux/make-deb.sh` (single `.deb` package; Qt is recommended, and the agent binary must not link Qt), `agent-installer.nsi`, `.github/workflows/release.yml`.
- Version source of truth: root workspace `Cargo.toml`.
- Any new dependency must also be added to `THIRD-PARTY-NOTICES`, `scripts/packaging/linux/build-packages.sh`, and `vcpkg` in the release workflow.
