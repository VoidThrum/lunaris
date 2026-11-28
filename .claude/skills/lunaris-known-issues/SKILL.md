---
name: lunaris-known-issues
description: Use when debugging or planning fixes in Lunaris Mini, before reporting a bug as new, or when a change touches session errors, chat by address, held mouse buttons, reconnecting, cursor hiding or session start.
---

# Suspected issues (inherited from 0.8.10)

Found by READING. None is reproduced: write the failing test first. Remove an entry when it is fixed or disproved.

| # | Where | What | Confidence |
|---|---|---|---|
| 1 | server `handle_agent_signaling` | `SignalingMessage::Error` from an agent falls into `_ => {}`: the viewer never hears why a session failed, and the host stays Busy until the viewer leaves. `Hub::route` sends the same unaddressed message to every direct client and link | high |
| 2 | agent `serve_link`, server links.rs | by-address computers get no chat: `set_chat` is called only in `handle_agent_socket`, and `serve_link` drops messages without a target | high |
| 3 | agent `handle_inbound_packet` | `HeldKeys` covers keys only: a mouse button held when the viewer is lost stays held | medium |
| 4 | agent `SessionEventHandler`, `media_hub::command_of` | WebRTC `Disconnected` sends Stop, and `stopped` is never cleared. If the connection recovers (the web page waits a grace time) the key frame request is ignored: connected, frozen | medium to high |
| 5 | agent `run_session_logic` | awaits session set-up and the 1.2 s encoder wait: other viewers' messages wait | high (mechanism), not measured |
| 6 | agent `handle_inbound_packet` | Ctrl+Alt+Shift+N sets a process-wide variable: all viewers | high |
| 7 | agent bridge.rs data channel | `set_bitrate` from a viewer is not clamped, unlike the session request (`clamp_stream_request`) | medium |
| 8 | agent `files.rs` `serve` | a refusal of anything but `hello` is answered with an empty id; a viewer waiting for its id hears nothing | medium |
| 9 | agent `files.rs` `serve` | list, mkdir, remove, upload writes are blocking calls on an async worker | high (mechanism), not measured |
| 10 | agent `InboundPacket::deserialize` | general channel: any text containing "Stop" becomes `GeneralStop`, which nothing handles: such a command is swallowed | high, small |
| 11 | lunaris-media `windows_nvenc.rs` `initialize_encoder` | `encode_config` stays null: the asked bitrate never reaches the encoder (preset's own); `set_bitrate` says "not wired yet" and only forces a key frame | high by reading; needs an NVIDIA Windows host |
| 12 | lunaris-media `windows_qsv.rs` `init_encoder` | halves the bitrate (comment: "500kbps units"; oneVPL counts in kbps), casts to i16 (overflow above 65 Mbps), no fourcc set, hand-written structs that do not look like oneVPL's. May never initialise; then Windows on Intel has no encoder. `set_bitrate` not wired | medium to high; needs Intel Windows |
| 13 | lunaris-media `WindowsAutoEncoder` | no software fallback: no native encoder means no picture, and the viewer is not told (see 1) | high by reading |
| 14 | lunaris-media `FfmpegEncoder` `set_bitrate` | AMF ignores bitrate changes (on purpose): slow links of AMD Windows hosts are not adapted to | high, upstream's choice |
| 15 | lunaris-media `FfmpegEncoder` `set_bitrate` | VAAPI reopens the encoder at every change: a key frame and a pause each time | high by design; not measured |
| 16 | client-qml `main.qml`, `video_helper.cpp` | no Back / Forward mouse buttons; with the pointer locked they go out as button 0, which the agent refuses | high |
| 17 | client-qml `convert_to_bgrx` (4:4:4) | untagged frames count as BT.709 limited, not as the requested colourspace like `frame_color` | medium, small |
| 18 | client-qml `vaapi_dmabuf_video_item.cpp` | `g_dmabufRenderFailed` is not cleared for the next stream (CUDA's is): one failure means CPU copies until the client is restarted | high, small |
| 19 | web `handleLogout` | signing out only forgets the token here; it stays valid (7 days) unless "Sign out everywhere" is used | high, upstream's design |
| 20 | web `App.tsx` | several texts are English only (no `t()`): "Failed to fetch host list", "Applications Directory" and others; QML: "Mouse Locked. Hold ESC to release." | high, small |

Not issues, though they look it: keys are never sent over WebTransport by the web client (on purpose); REMB is slow to lower the bitrate (on purpose); the legacy plain `ws://` login (on by default upstream, a setting).
