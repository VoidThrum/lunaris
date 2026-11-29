# Mini 3: picture, sound and input in the browser - Implementation Plan

> **For agentic workers:** execute inline with superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** a signed-in browser sees, hears and controls the computer, no slower than upstream's page (5%).

**Architecture:** plain ES modules in `agent/src/web/page/`: `input.js` (packets, keys, geometry; pure, tested with node), `viewer.js` (WebRTC, toolbar), `app.js` (pairing, sign-in). The agent's media path is unchanged.

**Spec:** `docs/superpowers/specs/2026-11-29-lunaris-mini-design.md`, "Trong phiên" and "Mượt".

## Global Constraints

- UDP 6869-6888 only for media. No STUN, no WebTransport.
- Quality: Auto, Sharp, Smooth. Codec H.265/AV1 only when the browser decodes it in hardware.
- Toolbar: full screen, display, sound, pointer lock, Ctrl+Alt+Del, quality, disconnect. Nothing else.

## Review Focus

- Tab hidden or window blurred with keys or a button down: released.
- Wi-Fi drops for 5 s: the picture comes back.
- Encoder cannot start: the page says so, control is given back.
- Display with odd size or more than one display: the pointer lands where clicked.
- A bitrate of 0 or 4 billion on the data channel: bounded.

### Tasks

- [ ] 1 agent: known issues 1, 3, 4, 7; UDP range; no STUN. [ ] 2 `input.js` with node tests. [ ] 3 `viewer.js`, page. [ ] 4 real session on Xvfb: picture, mouse, keys, sound track, revoke while streaming. [ ] 5 measure against upstream.
