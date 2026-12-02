---
name: lunaris-media
description: >-
  Use when working on screen capture, video encoders, codecs, bitrate, frame
  pacing, key frames, audio, cursor, input injection, black or frozen video,
  stutter, latency, or the lunaris-media crate in PhoLink.
---

# Picture, sound, and injected input

Media code lives in two places:
- **Agent**: `agent/src/bridge.rs`, `agent/src/media_hub.rs`, `agent/src/video/`.
- **`lunaris-media` crate**: `media/` (a copy of upstream `1dc3e66`, GPL-3.0-or-later; excluded from the root Cargo workspace so `Cargo.lock` stays small). Record any changes in `media/PHOLINK.md`. Later upstream revisions are AGPL — **never** copy from them without explicit user approval. Never place `lunaris-media` under a `vendor/` directory (CodeGraph skips `vendor`).

## Running `media/` tests

Copy root `Cargo.lock` into `media/`, run `cargo test --manifest-path media/Cargo.toml --lib --no-run`, then remove `media/Cargo.lock`. Execute the test binary inside `bwrap` without `/dev` and `/run`, then run `media/tests/x11.sh <program>`.

## Media pipeline chain

```text
create_screen_capture -> MediaPipeline::run -> create_encoder -> MediaEvent
  -> media_hub hand_out (64 events per viewer) -> media_event_task (4 frames)
  -> packager (H264Reader, H265Reader, LunarisAv1Payloader, LunarisVp9Payloader) -> rtp-writer thread
```

## Backend selection order

| Choice | Order |
|---|---|
| Wayland capture | capture service, KMS, portal, then X11; with `wayland_capture = portal`: portal, then X11. `LUNARIS_CAPTURE` overrides. |
| X11 capture | NvFBC, DRM/KMS, PipeWire, X11 |
| Windows capture | DXGI Desktop Duplication |
| Encoder, Linux | FFmpeg: NVENC, VAAPI, QSV, x264, SVT-AV1 |
| Encoder, Windows | Selected by capturing GPU: NVIDIA native NVENC (H.264 only), AMD FFmpeg AMF then native AMF, Intel native QSV. No software fallback unless FFmpeg is forced. See [encoders.md](./references/encoders.md). |
| Input, Wayland | `uinput`, then XTest (XTest does not reach Wayland windows) |
| Input, X11 | XTest, then `uinput` |
| Input, Windows | `SendInput`; if not elevated, blocked by UIPI without returning an error to the viewer |

Wayland detection relies on `XDG_SESSION_TYPE` alone in both capture and input: a wrong value in a service selects the wrong backend.

## Rules

- A dropped encoded frame breaks every subsequent frame: request a key frame.
- On `CaptureReinit` (resolution change, secure desktop), the pipeline rebuilds itself: shut down the encoder **before** stopping capture, because the encoder holds the capture's D3D11 device.
- Listed encoders are only candidates. Only `hardware_encoder_opens` proves an encoder works; a listed HEVC encoder may fail to open.
- Enable `yuv444` only where `yuv444_encodable` is true.
- Absolute pointer positions target the display set via `set_display`: multi-monitor changes touch capture and input together.
- Keys use US-keyboard virtual-key codes by position. Linux keys missing from the injector map fall back by position (`linux_position_of_unmapped_vk`).
- Pacing constants and capture re-initialization are ported from Sunshine and credited in comments: keep those references.
- The browser page depends on `host_cursor` JSON fields on `general` and `cursor`: `pointer_maybe_in_picture`, `pointer_in_picture`, `window_drag_watched`, `in_window_move_size`.

## Symptom triage

| Symptom | First place to look |
|---|---|
| Connected, no picture | Pipeline error in log, negotiated codec, key frame requested on connect (`SessionEventHandler`) |
| Frozen after brief network loss | `lunaris-known-issues` |
| Stutter | Debug logs: `"RTP writer metrics"`, `"Agent media ingress"`, `"Slow RTP write"` |
| Blurry picture | REMB in `setup_bridge_session`; the lowest-bitrate viewer caps the stream bitrate |
| Wrong colors | `encoder_csc_mode`, `media/src/colorspace.rs` |
| No input on Wayland | `/dev/uinput` permissions (`60-pholink-input.rules`) |
