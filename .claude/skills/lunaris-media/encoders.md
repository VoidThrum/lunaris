# Encoders (crate lunaris-media, `src/encode`)

Trait `VideoEncoder`: `initialize`, `encode`, `request_keyframe`, `set_bitrate`, `set_fps`, `shutdown`. Every command goes through it; what a backend really does differs:

| Backend | Codecs | Bitrate change | Remark |
|---|---|---|---|
| FFmpeg NVENC (Linux) | H.264, HEVC, AV1, 4:4:4 H.264 | codec context, key frame | DMA-BUF goes through EGL readback, not zero-copy |
| FFmpeg VAAPI (Linux) | H.264, HEVC, AV1 | `reopen` | driver refuses CBR: constant QP, no bitrate control at all |
| FFmpeg QSV (Linux) | H.264, HEVC, AV1 | codec context | |
| FFmpeg AMF (Windows, AMD) | H.264, HEVC, AV1 | ignored | native AMF is only its fallback |
| native NVENC (Windows) | H.264 | not wired | known issue 11 |
| native AMF (Windows) | H.264 in practice | properties | |
| native QSV (Windows) | listed: all | not wired | known issue 12 |
| libx264, libsvtav1 | software | codec context | SVT-AV1 at 1080p60 takes about 1 GB: probes use `hardware_only` |

## Choosing

- Linux: `select_encoder_candidates` in order NVENC, VAAPI, QSV, software; the preferred one first; each is tried until one opens.
- Windows: `WindowsAutoEncoder::initialize`, by the vendor id of the capture's D3D11 device. Anything that fails ends in an error.
- `StreamConfig::encoder_prefers_ffmpeg` (encoder "ffmpeg"): FFmpeg on Windows too.
- The agent asks `hardware_encoder_opens` for HEVC and AV1 before offering them (cached per codec and size).

## Linux, Wayland frames (`encode_dmabuf`)

1. VAAPI imports the DMA-BUF (`vaapi_convert_dmabuf`), unless the driver misreads the modifier.
2. Copy on the GPU through EGL into a VA surface (`vaapi_copy_dmabuf`).
3. EGL readback to the CPU, then the ordinary upload.

Each step down is remembered for the session and logged. High CPU on Wayland: look for "EGL readback".

## Windows, conversion

Capture is BGRA in D3D11. `d3d11_rgb_to_nv12` (own shaders, right chroma for thin text) for FFmpeg AMF; the D3D11 video processor in the native encoders.

## Rules

- FFmpeg options come from `sunshine_tables` (Sunshine's own tables): change the table, not the call.
- H.264 and HEVC leave as Annex-B with parameter sets in key frames; AV1 as whole temporal units. The packager depends on it.
- The encoder holds raw pointers to the capture's device: `shutdown` before the capture stops.
- A key frame after every bitrate change is expensive on slow links: do not add more.
- Hand-written `repr(C)` structs (NVENC, AMF, QSV, VAAPI) are ABI: check against the vendor's header, never by analogy.
