---
name: lunaris-platforms
description: Use when working on the Windows service, systemd units, login start, Wayland capture service, uinput, config files, the .deb, the NSIS installer or the build workflow of Lunaris Mini.
---

# Platforms, services, packaging

| Where | Runs as | Config |
|---|---|---|
| Linux desktop | user service `lunaris-mini`, started at login by `/usr/lib/lunaris-mini/start-session` (hands it the display) | `~/.config/lunaris-mini` |
| Linux without desktop | `lunaris-mini-system` (not enabled by itself), user lunaris-mini, hardened | `/var/lib/lunaris-mini` |
| Linux capture | `lunaris-mini-capture`, root, no network, never encodes | none |
| Windows | `LunarisMiniService`, a SYSTEM child in the console session | `%ProgramData%\LunarisMini` |

- One agent for each config file (`single.rs`).
- Files: `agent_config.json`, `web_access.json` (devices, password hash), `direct_tls_*.der`, `control.sock`. Mode 0600 through `write_private`.
- Units use `ProtectSystem=strict` and more: a new file, device or socket family needs its unit changed.
- Windows: `win_service.rs` is a port of Sunshine's service, keep its order; `secure_data_dir`; `harden_dll_search` first. The helper is trusted only from the agent's folder.
- Capture service: clients are checked by SO_PEERCRED, logind session and executable; read docs/linux-capture-service.md first.
- Replacing the program file restarts the agent (`watch_executable`).

## Packages

`stage.sh`, `make-deb.sh` (one package; Qt is recommended, the agent must not link it), `agent-installer.nsi`, `.github/workflows/release.yml`. Version: workspace `Cargo.toml`. A new dependency also goes into THIRD-PARTY-NOTICES, build-packages.sh and vcpkg in the workflow.
