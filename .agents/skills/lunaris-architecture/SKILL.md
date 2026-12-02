---
name: lunaris-architecture
description: >-
  Use when finding where something lives in PhoLink, understanding how the
  agent, browser page, approval window, and local channels fit together, or
  judging what a change reaches.
---

# PhoLink architecture

```text
GitHub Pages --the page only--> browser --WebTransport UDP 6868--> agent/src/web/direct.rs
browser --HTTPS/WSS TCP 6868--> agent/src/web/listener.rs --inbound--> run_session_logic
        <==WebRTC, UDP 6869-6888==> bridge.rs (one session) <- media_hub.rs (capture, encoder)
window (approval-helper) --approval-channel--> approval.rs --> web/control.rs
pholink pair ... --control.sock / admin pipe--> web/control.rs
```

## Workspace layout

| Part | Start from | Holds |
|---|---|---|
| `agent` | `src/lib.rs`: `run_agent`, `run_session_logic` | Services, session logic, CLI (`cli.rs`), config (`pairing.rs` `AgentConfig`), `bridge.rs`, `media_hub.rs`, `hub.rs`, `queue.rs`, `input.rs`, `keys.rs`, `share.rs`, `wake.rs`, `approval.rs`, `tls.rs`, `single.rs`, `status.rs`, `window_drag.rs`, `win_service.rs`, `capture_service.rs` |
| `agent/src/web` | see table below | Everything that decides who gets in, web routes, direct WebTransport, terminal, files, chat, WoL, reminders, activity log |
| `agent/src/web/page` | `app.js` (pairing, sign-in), `way.js` (how the computer is reached), `viewer.js` (session), `input.js`, `text.js` (pure) | One plain-ES-module page for both: embedded with `include_str!` (rebuild `agent` to see changes) and published to GitHub Pages by `pages.yml` on push to `main` |
| `common` | `SignalingMessage` (`src/lib.rs`) | All signaling messages between page and agent |
| `approval-channel` | `serve_answerer`, `run_answerer`, `serve_admin` | Checked local IPC channels (Unix domain socket on Linux, named pipes on Windows) |
| `approval-helper` | `qml/Main.qml`, `src/pending.rs`, `src/bridge.rs`, `src/qt_app.cpp` | Qt tray and approval/status window; asks the agent, decides nothing itself |
| `agent/src/xerrors.rs` | `xerrors::survive()` | Prevents X11 errors from terminating the agent (Linux) |
| `updater` | `restart.rs`, `verify.rs`, `release.rs` | Restart after upgrade (`watch_executable`); auto-update waits for a signing key |
| `media` | `media/src/` (`lunaris-media`, excluded from root workspace) | Screen capture (Wayland/X11/DXGI), encoders (NVENC/VAAPI/QSV/AMF/x264/SVT-AV1), audio, input injection |

## `agent/src/web`

| File | Holds |
|---|---|
| `net.rs` | Which addresses, `Host`, and `Origin` are served; LAN/VPN peer checks |
| `access.rs` | Devices, password (Argon2), pairing, nonces, sessions, view-only `watchers`; `web_access.json` |
| `listener.rs` | TLS, HTTP routes, WebSocket, `Web`, `Controller` (one device in control at a time, takeover, view-only), `admitted`, `candidate_of`, `sdp_of` |
| `direct.rs` | Entry point for the GitHub Pages client: QUIC, WebTransport (on `quinn`, by hand), 12-day certificates generated ahead |
| `control.rs` | Requests from the person at the computer (via `control.sock` / admin pipe) |
| `passkey.rs` | Per-device WebAuthn passkeys (30-day window from password, allowed only while nobody is in control) |
| `terminal.rs`, `shell.rs` | Browser terminal session lifecycle, PTY/shell spawning, cgroup/`PHOLINK_TERMINAL` cleanup (`terminal.json`) |
| `files.rs`, `inbox.rs` | One-way small file receiving from a browser device, per-file user approval, FD-relative safe writes |
| `chat.rs` | In-memory, bounded, rate-limited text chat between the controlling browser and the person at the computer |
| `remind.rs` | Active-control reminders at session start and every 15 minutes |
| `wol.rs` | Wake-on-LAN for other machines on local private networks (broadcast only, not for view-only devices) |
| `log.rs` | Activity log (`Log`) of who connected/acted, shown to the person at the computer |

## Constraints that cross files

- Read `lunaris-release-security` before touching `agent/src/web/`, `approval*`, or `tls.rs`.
- Ending a session closes the connection directly (`Controller::attach`), never through the inbound queue.
- A message a browser sends is addressed with its connection by the listener (`with_target`), regardless of what the payload claims.
- The page has no inline `<script>` or `style=""` attribute in HTML (strict CSP); styles set through the CSSOM are fine.
- Binary input packets: `agent/src/web/page/input.js` and `InboundPacket::deserialize` must change together.
- Linux (X11, Wayland) and Windows service: check every `cfg(target_os)` branch beside any change. Only Linux is compiled on this machine.
