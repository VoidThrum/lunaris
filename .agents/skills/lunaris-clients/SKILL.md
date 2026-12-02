---
name: lunaris-clients
description: >-
  Use when working on the PhoLink browser page in agent/src/web/page/ —
  viewer.js, input.js, app.js, way.js, phone/touch UI, terminal, files, chat,
  data channels, mouse, keyboard, pointer shape, clipboard, reconnecting, or
  quality.
---

# The browser page (`agent/src/web/page/`)

Plain ES modules with no build step. Run unit tests with `agent/tests/page/run.sh`.

- Put pure logic without DOM access in `input.js`.
- Route every user-facing string through `t()` in `text.js` (a test catches missing keys).
- Route all communication with the host computer through `way.js` (`Served`, `Direct`). `agent/tests/session/direct.mjs` runs the page as it behaves on GitHub Pages.
- Key page modules: `app.js` (pairing, sign-in), `way.js` (transport), `bind.js` (link pairing commitment), `viewer.js` (WebRTC session), `input.js` (binary input encoding), `phone.js` & `touch.js` (mobile UI), `keysmenu.js` & `sendkeys.js` (key shortcuts), `terminal.js` & `shell.js` + `xterm*.js` (browser terminal), `files.js` (file send), `chat.js` (chat), `passkey.js` (WebAuthn), `wake.js` & `others.js` (wake & WoL), `guard.js` (terminal/output safety), `text.js` (i18n strings).

## Mobile / phone support

`phone.js` and `touch.js` preserve Lunaris's phone controls (`StreamPlayer.tsx`, `touchGestures.ts` at `6f588f2`): touchpad with a drawn pointer, direct touch, the bar, the sheet, and the keys bar. It was accidentally removed once without approval — **do not cut it**. Verify phone visibility on a rendered screenshot, never by DOM inspection alone.

## WebRTC data channels (created by the agent)

| Label | Delivery | Content |
|---|---|---|
| `general`, `cursor` | ordered / unordered, no retransmit | `host_cursor` JSON, drop out-of-order by `seq` |
| `mouse_absolute`, `mouse_relative` | unordered, no retransmit | positions, deltas |
| `mouse_reliable` | ordered, reliable | buttons, wheel, and the position right before each |
| `keyboard` | ordered, reliable | keys |
| `clipboard` | ordered, reliable | `{"type":"clipboard","text"}`, only when enabled at the computer |

Binary packets are big-endian (must stay in sync with `InboundPacket::deserialize`):
- **Mouse**: `0` relative (`i16 dx, dy`), `1` absolute (`i16 x, y, width, height, u32 sequence`), `2` button (`down`, `1..=5`), `3` wheel.
- **Keyboard**: `0` key (`down`, `modifiers`, `u16 virtual key`), `1` text.

## Learned the hard way

- `preventDefault` on `pointerdown` swallows `mousedown`: mouse buttons stopped working.
- Splitting positions and buttons across channels caused clicks to land where the pointer used to be: use one sequence across all mouse channels and send position with the button.
- mDNS ICE candidates cost ~1 s, and browser-initiated DTLS another ~1 s: `candidate_of` inserts the connection's address and the SDP answer uses `setup:passive`.
- Audio requires a user gesture: video starts muted and unmutes on the first click.
- Every async handler must verify it still belongs to the active connection (`this.pc !== pc`, `this.line === mine`, `turn` in `app.js`).
- Pointer positions are sent in display pixels: any other unit rounds down to an adjacent pixel on the host.
- Guard against user actions while waiting: read `way` and `me` once, and check `still(mine)` after every `await` (`races.mjs`). Otherwise a link secret or password can leak to another computer.
- WebTransport with `serverCertificateHashes`: P-256, 14 days maximum. Chrome prompts for local network access first and holds the connection until answered. Firefox 158 refuses.

## After visual changes

Regenerate README screenshots, inspect them, and commit them with the change:

```bash
docs/images/make/run.sh <pholink> <pholink-helper>
```

Use release builds; the script uses isolated networks so no real addresses leak into screenshots.
