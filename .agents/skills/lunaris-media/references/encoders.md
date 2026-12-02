# Encoders (`lunaris-media`, `media/src/encode`)

Trait `VideoEncoder`: `initialize`, `encode`, `request_keyframe`, `set_bitrate`, `set_fps`, `shutdown`. Every command goes through this trait, but backend behavior varies:

| Backend | Codecs | Bitrate change | Remark |
|---|---|---|---|
| FFmpeg NVENC (Linux) | H.264, HEVC, AV1, 4:4:4 H.264 | codec context, key frame | DMA-BUF goes through EGL readback, not zero-copy |
| FFmpeg VAAPI (Linux) | H.264, HEVC, AV1 | `reopen` | Driver refuses CBR: constant QP, no bitrate control at all |
| FFmpeg QSV (Linux) | H.264, HEVC, AV1 | codec context | |
| FFmpeg AMF (Windows, AMD) | H.264, HEVC, AV1 | ignored | Native AMF is only its fallback |
| Native NVENC (Windows) | H.264 | not wired | See `lunaris-known-issues` |
| Native AMF (Windows) | H.264 in practice | properties | |
| Native QSV (Windows) | listed: all | not wired | See `lunaris-known-issues` |
| `libx264`, `libsvtav1` | software | codec context | SVT-AV1 at 1080p60 uses ~1 GB RAM: probes use `hardware_only` |

## Choosing an encoder

- **Linux**: `select_encoder_candidates` tries NVENC, VAAPI, QSV, then software (putting the preferred encoder first) until one opens.
- **Windows**: `WindowsAutoEncoder::initialize` picks by the vendor ID of the capture's D3D11 device; failure returns an error (no software fallback).
- `StreamConfig::encoder_prefers_ffmpeg` (encoder `"ffmpeg"`): forces FFmpeg on Windows as well.
- The agent checks `hardware_encoder_opens` for HEVC and AV1 before advertising them (cached per codec and resolution).

## Linux Wayland frames (`encode_dmabuf`)

1. VAAPI imports the DMA-BUF directly (`vaapi_convert_dmabuf`), unless the driver misreads the modifier.
2. GPU copy via EGL into a VA surface (`vaapi_copy_dmabuf`).
3. EGL readback to CPU memory, then normal upload.

Each fallback step is remembered for the session and logged. For high CPU on Wayland, check logs for `"EGL readback"`.

## Windows color conversion

DXGI captures BGRA in D3D11. `d3d11_rgb_to_nv12` (custom shaders with crisp chroma for thin text) feeds FFmpeg AMF; native encoders use the D3D11 video processor.

## Rules

- FFmpeg options come from `sunshine_tables` (Sunshine's tables): edit the table, not the call site.
- H.264 and HEVC output Annex-B with parameter sets on key frames; AV1 outputs complete temporal units. The RTP packager depends on this.
- Encoders hold raw pointers to the capture device: call `shutdown` before stopping capture.
- A key frame on every bitrate change hurts slow links: do not add extra forced key frames.
- Hand-written `repr(C)` structs (NVENC, AMF, QSV, VAAPI) are ABI contracts: verify against vendor headers, never by guesswork.
