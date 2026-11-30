---
name: lunaris-clients
description: Use when working on the browser page of PhoLink - viewer.js, input.js, app.js, data channels, mouse, touch, keyboard, pointer shape, clipboard, reconnecting, quality.
---

# The page

Plain ES modules, no build step. `agent/tests/page/run.sh`. Put logic without DOM in `input.js`. Every text goes through `t()` (`text.js`, a test finds what is missing); what reaches the computer through `way.js` (`Served`, `Direct`). `agent/tests/session/direct.mjs` runs the page as it is on GitHub.

`phone.js` and `touch.js` are what Lunaris has for phones (StreamPlayer.tsx, touchGestures.ts at 6f588f2): touchpad with a drawn pointer, direct touch, the bar, the sheet, the keys bar. It was left out once without being asked for; do not cut it. Whether something is seen on a phone is checked on the screenshot, not by its DOM.

## Data channels (the agent creates them)

| Label | Delivery | Content |
|---|---|---|
| `general`, `cursor` | ordered / unordered, no retransmit | `host_cursor` JSON, drop by `seq` |
| `mouse_absolute`, `mouse_relative` | unordered, no retransmit | positions, deltas |
| `mouse_reliable` | ordered, reliable | buttons, wheel, and the position right before each |
| `keyboard` | ordered, reliable | keys |
| `clipboard` | ordered, reliable | `{"type":"clipboard","text"}`, only when on at the computer |

Packets, big-endian. Mouse: 0 relative (i16 dx, dy), 1 absolute (i16 x, y, width, height, u32 sequence), 2 button (down, 1 to 5), 3 wheel. Keyboard: 0 key (down, modifiers, u16 virtual key), 1 text.

## Learned the hard way

- `preventDefault` on `pointerdown` swallows `mousedown`: buttons stopped working.
- Positions and buttons on different channels: a click landed where the pointer had been. One sequence for all mouse channels, position with the button.
- mDNS candidates cost about 1 s, DTLS opened by the browser another: `candidate_of` puts in the connection's address, the answer says `setup:passive`.
- Sound only after a gesture: the video starts muted and is unmuted at the first click.
- Every handler checks that it still is the current connection (`this.pc !== pc`, `this.line === mine`, `turn` in app.js).
- Positions are sent in pixels of the display: any other unit is rounded down to a neighbouring pixel at the computer.
- What the person does while the page waits: read `way` and `me` once, look with `still(mine)` after every wait (`races.mjs`). A link's secret and a password went to another computer.
- WebTransport with `serverCertificateHashes`: P-256, 14 days at most. Chrome asks for local network access first; until it is answered the connection waits. Firefox 158 refuses.

## After a change of the look

Take the pictures of the README anew, look at them and commit them with the change: `docs/images/make/run.sh <pholink> <pholink-helper>` (release builds; its networks are its own, so no real address gets into a picture).
