# Mini 3: picture, sound and input in the browser - Implementation Plan

> **For agentic workers:** execute inline with superpowers:executing-plans. Steps use checkbox (`- [x]`) syntax.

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

- [x] 1 agent: known issues 1, 3, 4, 7; UDP range; no STUN. [x] 2 `input.js` with node tests. [x] 3 `viewer.js`, page. [x] 4 real session on Xvfb: picture, mouse, keys, sound track, revoke while streaming. [x] 5 measure against upstream.

## Measured (2026-11-29, RTX 3060, NVENC H.264, 1280x720 at 60, noisy picture, loopback, Chrome on Xvfb, software decoding)

Upstream's agent (99de6c9) and this one with the same viewer code; 8 starts, 20 s of stream, 60 presses. `first`: ms to the first picture; `input`: ms from a press to the picture that shows it.

| | fps | dropped | Mbps | jitter buffer | interval deviation | input p50 / p90 | first |
|---|---|---|---|---|---|---|---|
| upstream, run 1 | 59.99 | 0 | 15.9 | 3.36 | 1.58 | 18.8 / 28.5 | 1199-3832 |
| upstream, run 2 | 60.03 | 0 | 15.9 | 3.32 | 1.69 | 24.3 / 38.3 | 272-2809 |
| mini, run 1 | 59.98 | 0 | 16.0 | 3.35 | 1.64 | 19.1 / 27.8 | 272-716 |
| mini, run 2 | 59.98 | 0 | 15.9 | 3.39 | 1.77 | 19.0 / 36.1 | 259-525 |

Not measured: another computer over Wi-Fi or a VPN, Windows, Wayland, hardware decoding, sound (the isolated agent had no sound server).

After the cut (plan 5): 59.98 fps, 0 dropped, jitter buffer 3.41, interval deviation 1.82, first picture 267-490. Input to picture, p50 of four alternating runs each: upstream 19.5, 29.7, 32.5, 17.8 (mean 24.9); mini 27.9, 21.1, 18.9, 30.6 (mean 24.6). Single runs differ by more than the programs do. Sound: checked with a PipeWire of its own (the output's monitor, never the microphone).
