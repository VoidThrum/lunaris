---
name: lunaris-platforms
description: Use when working on the Windows service, systemd units, Wayland capture service, uinput, approval helper, agent config file, file access limits, autostart, AppImage, deb, rpm, NSIS installers, Docker or the release workflow of Lunaris Mini.
---

# Platforms, services, packaging

## How the agent runs

| Where | Runs as | Config |
|---|---|---|
| Linux desktop | systemd user service (or login entry), the desktop user | `~/.config/lunaris-agent/agent_config.json` |
| Linux headless | `lunaris-agent-system`, user lunaris-agent, hardened | `/var/lib/lunaris-agent` |
| Linux capture | `lunaris-capture`, root, no network, never encodes | none |
| Windows | `LunarisAgentService`, a SYSTEM child in the console session | `%ProgramData%\Lunaris` |
| Server gateway | child of the server, `--bridge-only` | `<data>/gateway` |

`main_async` (agent lib.rs) picks the mode. One agent for each config file (`single.rs`): two push each other off the server.

Units run with `ProtectSystem=strict` and more: a new file, device, socket family or child process of a service needs its unit changed (deb, rpm and Arch copies; `service.rs` writes another copy for the server).

## Config file

`AgentConfig` (pairing.rs) holds passwords and keys: mode 0600, written through a new file and renamed (`write_private`). Change one value with `update_config_file` (it reads the file again); `save_config` of a running config overwrites what others changed. Settings and sources take `CONFIG_WRITES`. A config that exists but cannot be read is left alone.

## File access (agent files.rs)

Every path from a peer: `resolve`, or `resolve_entry` for remove and rename (the link itself, not its target). Then open with `open_inside`, which checks what was really opened (links swapped in between). Names through `safe_name`. Uploads go to `.lunaris-part`, checked again in `finish_upload`. RustDesk's file manager uses the same checks. "home" of the Windows service is the logged-on user's profile, not SYSTEM's. A new file operation without these is a hole: the Windows agent is SYSTEM.

## Windows

- `win_service.rs` is a port of Sunshine's service, function by function: keep the references and the order.
- `secure_data_dir`: SYSTEM and Administrators only; refuses links. The same SDDL is in server `win_acl.rs`.
- The approval helper is trusted only from the agent's own folder.
- A console user can change (session change event): the child is restarted.
- `harden_dll_search` first: no DLLs from the working directory.
- Remote update works only here (`remote_update.rs`); Linux agents have no root.

## Linux

- `lunaris-capture`: clients are checked by SO_PEERCRED, logind session and executable. `--allow-appimage` is weak, by design documented so. Read docs/linux-capture-service.md first.
- Replacing the program file restarts the agent (`watch_executable`).

## Approval

agent `approval.rs` <-> `approval-channel` <-> `approval-helper` (Qt tray). Lines of JSON after a marker; unknown lines from the other side must be survivable (versions mix). One helper at a time; gone means declined.

## Packaging

| Output | Made by |
|---|---|
| deb, rpm, Arch | `scripts/packaging/linux/build-packages.sh` |
| server deb | `make-server-deb.sh` |
| AppImage | `build-appimages.sh` |
| Windows | `agent-installer.nsi`, `server-installer.nsi`, `client-desktop-installer.nsi` |
| Docker | `Dockerfile` |

File names are a contract: `release_files` (server install.rs), agent.sh, agent.ps1, `remote_update.rs`, `serverInfo.ts`, release.yml. Rename in all or none. Dependency added: deb control in make-deb.sh, `lunaris.spec`, PKGBUILD, AppImage container, vcpkg in release.yml, THIRD-PARTY-NOTICES. The agent must link neither Qt nor a dynamic FFmpeg (build-packages.sh checks). Version: workspace `Cargo.toml`.

The release job runs on any `v*` ref, also when started by hand: see lunaris-release-security before starting the workflow.
