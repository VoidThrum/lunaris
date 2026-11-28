# Native client: decoding, presentation, window

## Path of a frame

RTP packets -> reader task (queue of 4096) -> decode thread (`handle_remote_track`): reorder, depacketize -> `HardwareDecoder::decode` -> `process_frame` -> one presenter.

| Codec | Assembled | After a loss |
|---|---|---|
| H.264 | single NAL, STAP-A, FU-A | waits for an IDR; parameter sets are kept and put before it |
| H.265 | single, AP, FU | waits for an IRAP, same |
| AV1 | `Av1Assembler`: whole temporal unit | PLI |

No VP8 / VP9 here. A gap counts as lost after 120 ms; PLI at most every 500 ms, and once a second until the first frame.

## Decoder (`HardwareDecoder::open`)

- Linux: VAAPI on the GPU that drives the display first when it is not NVIDIA (`display_gpu.rs`), then CUDA, VAAPI, VDPAU. Windows: D3D11VA on Qt's adapter, then D3D11VA, DXVA2, CUDA. macOS: VideoToolbox.
- Only devices the decoder really uses are given to it (`codec_decodes_on`); libdav1d uses none.
- AV1: FFmpeg's own `av1` on a GPU, and `fall_back_to_software` when the first key frames fail; remembered for the process.
- Software: slice threads (frame threads add delay).
- `extra_hw_frames` counts every surface held outside the decoder (on screen, pacing queue, `luma_tap`). Holding one more needs one more, or decoding stalls.

## Presenters (first that works)

| Presenter | File | When |
|---|---|---|
| CUDA to OpenGL | `gpu_video_item.cpp` | OpenGL on NVIDIA |
| DMA-BUF to OpenGL (EGL) | `vaapi_dmabuf_video_item.cpp` | VAAPI, Linux |
| D3D11 | `d3d11_video_item.cpp` (port of moonlight-qt, separate devices) | Windows |
| CPU, QVideoSink | `video_helper.cpp` | else; 4:4:4 always |

A presenter that fails marks itself failed and the decoder falls back by itself. `present_backend_label` and `fallback_reason` tell which (stats overlay).

## Ownership and locks

- A frame handed over with `true` belongs to the renderer (freed with `lunaris_release_video_frame`); with `false` still to the decoder. Both or neither means a double free or a leak.
- CUDA: `ACTIVE_CUDA_FRAME` keeps the frame while it is drawn.
- DMA-BUF: file descriptors are duplicated and closed by the item, also when refused. Lock order: the item's `m_mutex`, then `g_frameMutex`; `g_frameMutex` only around the queue. The frame on screen belongs to the render thread alone.
- D3D11: `g_renderMutex`, `g_sessionMutex`, `g_frameMutex`, `g_qtDeviceMutex`; the render context only on the render thread.
- OpenGL between `beginExternalCommands` and `endExternalCommands`; GL objects freed on the render thread.
- `VideoOutput` stays visible under the native items: hiding and showing it again leaves it black.
- Colour: `frame_color` and `video_yuv_coefficients`; D3D11 has its own copy in C++. Change both.

## Window (main.qml)

- Streams only from a link; `hasConnectionArgs` says the window exists for one stream and quits after it.
- Positions go through `mapToItem(videoContainer, ...)`: display modes fit, fill, stretch, native.
- System shortcuts: `wantsSystemKeys` by `systemKeysKind` (X11 grab, Wayland compositor, Windows none). Ctrl+Alt+Esc always gives them back.
- Pointer locked: `InputEventFilter` in C++ takes mouse events before QML (Windows: raw input). Unlocked: the MouseArea. A button or wheel change needs both.
- ESC held 1.2 s unlocks; a short press is sent on release.
- Lost focus releases every key (`releaseAllKeys`).
- Texts from outside: `textFormat: Text.PlainText`.
- Qt 6.4 (Ubuntu 24.04) is supported: nothing newer without a check (see `Theme.qml`).
- Settings: `ViewPrefs.qml`, saved as JSON by `saveStore`.

## Diagnosis

`LUNARIS_CLIENT_STATS=1` (or 2: each frame), `LUNARIS_CLIENT_CUDA_GL`, `LUNARIS_CLIENT_DMABUF_GL`, `LUNARIS_DISABLE_CUDA`.
