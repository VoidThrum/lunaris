---
name: lunaris-clients
description: Use when working on the web client (React, App.tsx, StreamPlayer.tsx) or the native client (client-qml, QML, cxx-qt, decoder), their data channels, input packets, reconnecting, clipboard, gamepad, files, deep links or translations in Lunaris Mini.
---

# Both viewers

A change to what is sent or shown usually belongs in `web` AND `client-qml`. Pairs to keep in step:

| Web | Native |
|---|---|
| `StreamPlayer.tsx` | `client-qml/src/bridge.rs`, `qml/main.qml` |
| `keyboard.ts` | `client-qml/src/input.rs` |
| `pointerInPicture.ts` | `pointer_in_picture.rs` |
| `fileSession.ts`, `FileManager.tsx` | `client-qml/src/files.rs`, `FileManager.qml` |
| `share.ts`, `gamepad.ts` | `client-qml/src/share.rs`, `client-qml/src/gamepad.rs` |
| `streamOptions.ts` | `StreamOptions.qml` |
| `i18n.ts` | `I18n.qml` |
| `accessRequest.ts` | `session_info.rs` |

Chat and the dashboard are web only.

Read before working there: [web-ui.md](web-ui.md) (App.tsx, CSS, texts), [native-video.md](native-video.md) (decoder, GPU presentation, QML window, native input).

## Data channels (the agent creates them)

| Label | Delivery | Content |
|---|---|---|
| `general` | ordered, reliable | u16 length + JSON: `set_bitrate`, `set_fps`; from the agent: host_cursor, source_* |
| `cursor` | unordered, no retransmit | host_cursor; drop by sequence number |
| `mouse_absolute`, `mouse_relative` | unordered, no retransmit | packets below |
| `mouse_reliable` | unordered, reliable | buttons, wheel, game mouse |
| `keyboard` | ordered, reliable | keys, text |
| `clipboard` | ordered, reliable | `{"type":"clipboard","text"}` |
| `gamepad` | unordered, no retransmit | 17-byte states, repeated each second |
| `files` | own connection, ordered | JSON and 48 KiB chunks (stay below 65535) |

Packets, big-endian (`InboundPacket::deserialize`). Mouse: 0 relative (i16 dx, dy, u32 time), 1 absolute (i16 x, y, width, height, u32 sequence), 2 button (down, 1 to 5), 3 high-resolution wheel, 4 wheel, 5 game mouse on/off. Keyboard: 0 key (down, modifiers, u16 virtual key), 1 text (u16 bytes, UTF-8). Over WebTransport a channel byte goes first (4 reliable, 5 absolute, 6 relative); keys stay on the data channel.

## Web

- Logic is in plain `.ts` files with tests in `web/tests` (node --test). Put new logic there; the components have no tests.
- `StreamPlayer.tsx`: refs hold what event handlers read; one large effect owns the WebSocket and its dependency list decides when the session restarts. Adding a dependency restarts the stream.
- Every handler checks that it still is the current one (`wsRef.current !== ws`, `pcRef.current !== pc`).
- Lost connections: `tryReconnect`, `reconnect.ts`. A `disconnected` peer has a grace time before it counts as lost.
- Phones: no pointer lock, no full screen on iPhone (`pageLocks.ts`). Clipboard, controllers and WebTransport need a secure page.
- Text: `t('English')`; an untranslated key shows English.

## Native

- Opens only from `lunaris://` links. `deeplink.rs` judges them: a link is untrusted data, connects without a question only to a trusted server AND account; a ticket is traded only once it may connect. Values are bounded there.
- The server's self-signed certificate is accepted only by the fingerprint in the link (`server_cert.rs`).
- Threads: Qt UI; a tokio runtime for each stream; one decode thread; presentation items in C++ (`gpu_video_item.cpp`, `d3d11_video_item.cpp`, `vaapi_dmabuf_video_item.cpp`).
- Rust to QML goes through statics that QML timers poll (`pollStats` 1 s, `pollCursor` 16 ms, `pollEvents` 100 ms), not signals from other threads. Reset such a static in `stop_stream`, or the next session sees it.
- `stop_stream` joins the decode thread: nothing there may wait for the UI.
- Packet loss: reorder buffer, then PLI; after loss H.264/H.265 wait for a key frame. H.264 4:4:4 is decoded in software.
- cxx-qt bridge functions: `#[qinvokable]` snake_case is camelCase in QML.
- It depends on the `agent` crate (direct handshake, a keymap).
