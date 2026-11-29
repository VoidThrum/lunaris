---
name: lunaris-architecture
description: Use when finding where something lives in Lunaris Mini, understanding how agent, page, window and local channels fit together, or judging what a change reaches.
---

# Lunaris Mini architecture

```
browser --HTTPS/WSS 6868--> agent/src/web/listener.rs --inbound--> run_session_logic
        <==WebRTC, UDP 6869-6888==> bridge.rs (one session) <- media_hub.rs (capture, encoder)
window (approval-helper) --approval-channel--> approval.rs --> web/control.rs
lunaris-mini pair ... --control.sock / admin pipe--> web/control.rs
```

| Part | Start from | Holds |
|---|---|---|
| `agent` | `src/lib.rs`: `run_agent`, `run_session_logic` | services, session logic, CLI (`cli.rs`), config (`pairing.rs` `AgentConfig`) |
| `agent/src/web` | see below | everything that decides who gets in |
| `agent/src/web/page` | `app.js` (pairing, sign-in), `viewer.js` (session), `input.js` (packets, pure) | the page, embedded with `include_str!`: rebuild to see a change |
| `common` | `SignalingMessage` | all messages between page and agent |
| `approval-channel` | `serve_answerer`, `run_answerer`, `serve_admin` | checked local channels (Unix socket, Windows pipes) |
| `approval-helper` | `qml/Main.qml`, `src/pending.rs` | tray and window; asks the agent, decides nothing |
| `updater` | `restart.rs` | restart after an upgrade; the rest waits for a signing key |

## agent/src/web

| File | Holds |
|---|---|
| `net.rs` | which addresses, `Host` and `Origin` are served |
| `access.rs` | devices, password, pairing, nonces, sessions; `web_access.json` |
| `listener.rs` | TLS, routes, WebSocket, `Controller` (one device at a time, takeover), `admitted`, `candidate_of`, `sdp_of` |
| `control.rs` | requests of the person at the computer |

## Constraints that cross files

- Read the rules in lunaris-release-security before touching `web/`, `approval*`, `tls.rs`.
- Ending a session closes the connection directly (`Controller::attach`), never through the inbound queue.
- A message a browser sends is addressed with its connection by the listener (`with_target`), whatever it says.
- The page has no inline script or style attribute in HTML (CSP); styles through the CSSOM are fine.
- Packets: `input.js` and `InboundPacket::deserialize` change together.
- Linux (X11, Wayland), Windows service: check every `cfg(target_os)` branch beside the change. Only Linux is compiled here.
