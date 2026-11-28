---
name: lunaris-architecture
description: Use when finding where something lives in Lunaris Mini, understanding how server, agent, web, client-qml, approval helper, common or updater fit together, or judging what a change reaches.
---

# Lunaris Mini architecture

Direction (docs/superpowers/specs/2026-11-29-lunaris-mini-design.md): one install, the agent itself serves the web page on HTTPS port 6868, LAN/VPN only. `server`, `client-qml`, `client-desktop` and most of `web` still exist but are DELETED in plan 5: do not extend them. Connectors (Sunshine, RDP, VNC, RustDesk) and the RustDesk host are gone.

Identity is `lunaris-mini` everywhere (program, services, folders, sockets, pipe): a real Lunaris may run on the same computer. Test: `nothing_is_shared_with_the_original`.

Remote desktop. The server signals and manages; picture, sound and input go over WebRTC between viewer and agent (through TURN when needed), never through the server's API.

```
web (React) / client-qml  --WebSocket /ws/client--> server <--/ws/agent-- agent
          \______________ WebRTC: media + data channels ______________/
server --links.rs--> agent direct.rs /ws/server    (computer added by address)
approval-helper <--approval-channel (local)--> agent
```

| Part | Start from | Notes |
|---|---|---|
| `common` | `src/lib.rs` | Every message: `SignalingMessage`, `AgentMessage`, `ServerToAgentMessage`, `ClientMessage` |
| `server` | `src/lib.rs` | All routes. `signaling.rs` sessions, `links.rs` by address, `host_settings.rs`, `sources.rs`, `gateway.rs`, `security.rs`, `install.rs` |
| `agent` | `src/lib.rs` | `run_agent`. `bridge.rs` one viewer's WebRTC session, `media_hub.rs` shared capture/encoder, `direct.rs` no-server access, `files.rs`, `settings.rs`, `pairing.rs` (`AgentConfig`), `cli.rs` |
| `web` | `src/App.tsx` | `components/StreamPlayer.tsx` is the viewer; plain `.ts` modules hold the tested logic |
| `client-qml` | `src/bridge.rs`, `qml/main.qml` | Native viewer; `client-desktop` is its program. Depends on `agent` |
| `approval-helper` | `src/helper.rs` | Optional tray; channel in `approval-channel` |
| `updater` | `src/lib.rs` | Release address, versions, signature check; used by agent and server |

## The way in (Lunaris Mini)

`run_agent` starts one listener: `agent/src/web/` on port 6868, HTTPS only. `direct::run_listener` and `run_server_connection` are compiled but never started (`SERVER_CONNECTION`); they go when the browser session replaces them.

| File | Holds |
|---|---|
| `net.rs` | which addresses, `Host` and `Origin` are served |
| `access.rs` | devices, password, pairing, nonces, sessions; `web_access.json` |
| `listener.rs` | TLS, routes, WebSocket, `Controller` (one device at a time), `admitted` (what a browser may send) |
| `control.rs` | socket for `lunaris-mini pair`, `devices`, `revoke`, `password` (Unix only so far) |

Rules: signature before password (strangers never reach Argon2 and lock nobody out); count a try before checking it; one refusal (`Denied`) for everything; an unreadable access file means no listener. A new guard needs a test that fails when the guard is removed: remove it once and look.

## Constraints that cross files

- Old agents and old servers must keep working: messages only grow (lunaris-recipes).
- Two copies kept in step by test vectors: the direct handshake, `agent/src/direct/handshake.rs` and `server/src/links.rs`.
- Both viewers: a viewer feature usually needs `web` and `client-qml`.
- Linux (X11, Wayland), Windows service (SYSTEM) and user agent differ. Check every `cfg(target_os)` branch beside the change.
- What a person at the computer chose is never widened from the server (`remote_widening`).
- Passwords and source fields are never logged and never returned in listings.
- `lunaris-*` crate names stay: renaming them breaks upstream merges.

## Deeper

Read before working there: [flows.md](flows.md) (connection, media, access, locks).
