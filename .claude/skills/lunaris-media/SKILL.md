---
name: lunaris-media
description: Use when working on screen capture, encoders, codecs, bitrate, frame pacing, key frames, sound, cursor, input injection, black or frozen picture, stutter, latency, or the lunaris-media crate in PhoLink.
---

# Picture, sound and injected input

The code is in two places. The agent: `bridge.rs`, `media_hub.rs`, `video/`. The crate `lunaris-media`: in `media/` (a copy of `1dc3e66`, GPL; not a workspace member, so `Cargo.lock` stays small). Note what is changed in `media/PHOLINK.md`. Later upstream revisions are AGPL: never copy from them without the user's decision. Never in a folder named `vendor`: CodeGraph skips those.

Its tests: copy `Cargo.lock` to `media/`, `cargo test --manifest-path media/Cargo.toml --lib --no-run`, remove it again; run the program in bwrap without /dev and /run, then `media/tests/x11.sh <program>`.

## Chain

```
create_screen_capture -> MediaPipeline::run -> create_encoder -> MediaEvent
  -> media_hub hand_out (64 events a viewer) -> media_event_task (4 frames)
  -> packager (H264Reader, H265Reader, LunarisAv1Payloader, LunarisVp9Payloader) -> rtp-writer thread
```

| Choice | Order |
|---|---|
| Wayland capture | capture service, KMS, portal, then X11; `wayland_capture = portal`: portal, then X11. `LUNARIS_CAPTURE` wins |
| X11 capture | NvFBC, DRM/KMS, PipeWire, X11 |
| Windows capture | DXGI Desktop Duplication |
| Encoder, Linux | FFmpeg: NVENC, VAAPI, QSV, x264, SVT-AV1 |
| Encoder, Windows | by the GPU that captures: NVIDIA native NVENC (H.264 only), AMD FFmpeg AMF then native AMF, Intel native QSV. No software fallback unless FFmpeg is forced. Details: [encoders.md](encoders.md) |
| Input, Wayland | uinput, then XTest (does not reach Wayland windows) |
| Input, X11 | XTest, then uinput |
| Input, Windows | SendInput; not elevated: blocked by UIPI without an error to the viewer |

Wayland is decided by `XDG_SESSION_TYPE` alone, in capture and in input: wrong in a service means the wrong backend.

## Rules

- A dropped encoded frame breaks every later one: ask for a key frame.
- The pipeline rebuilds itself on `CaptureReinit` (resolution change, secure desktop): the encoder goes before the capture, it holds the capture's D3D11 device.
- Listed encoders are candidates. Only `hardware_encoder_opens` proves one; a listed HEVC encoder may not work.
- `yuv444` only where `yuv444_encodable`.
- Absolute pointer positions go to the display given with `set_display`: multi-monitor changes touch capture and input together.
- Keys are virtual-key codes of a US keyboard at that position. Linux keys the injector lacks go by position (`linux_position_of_unmapped_vk`).
- Pacing constants and the capture re-initialisation are ports of Sunshine, named in comments: keep those references.
- The page depends on the fields of `host_cursor` (JSON on `general` and `cursor`): `pointer_maybe_in_picture`, `pointer_in_picture`, `window_drag_watched`, `in_window_move_size`.

## Symptoms

| Symptom | First look |
|---|---|
| Connected, no picture | pipeline error in the log, codec negotiated, key frame requested on connect (`SessionEventHandler`) |
| Frozen after a short network loss | lunaris-known-issues |
| Stutter | log lines "RTP writer metrics", "Agent media ingress", "Slow RTP write" (debug level) |
| Blurry | REMB in `setup_bridge_session`; the lowest viewer sets the bitrate |
| Wrong colours | `encoder_csc_mode`, lunaris-media `colorspace.rs` |
| No input on Wayland | /dev/uinput rights (`60-pholink-input.rules`) |
