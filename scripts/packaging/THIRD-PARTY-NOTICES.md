# Third-party components in PhoLink packages

PhoLink is free software under the GNU General Public License v3.0 or
later (`GPL-3.0-or-later`, see `LICENSE`), a modified version of Lunaris,
Copyright (c) collyn and contributors (https://github.com/collyn/lunaris). Its
corresponding source code is the PhoLink repository
(https://github.com/VoidThrum/pholink). It has a modified copy of
https://github.com/collyn/lunaris-media (same author, GPL-3.0-or-later, revision
1dc3e66) in `media`; `media/PHOLINK.md` says what was changed.

The packages also contain the components below. All are GPL-3.0-compatible;
nothing "nonfree" is included.

## Linux package

| Component | Licence | Source |
|-----------|---------|--------|
| FFmpeg 8.1 (libavcodec, libavutil, libswscale, …), built with `--enable-gpl`; statically linked | GPL-2.0-or-later (as built) | https://github.com/FFmpeg/FFmpeg/tree/n8.1 |
| x264 (stable branch; commit in `x264/VERSION`), statically linked | GPL-2.0-or-later | https://code.videolan.org/videolan/x264 |
| SVT-AV1 2.3, statically linked | BSD-3-Clause-Clear + AOM Patent License 1.0 (royalty-free) | https://gitlab.com/AOMediaCodec/SVT-AV1 |
| dav1d 1.5 (statically linked) | BSD-2-Clause | https://code.videolan.org/videolan/dav1d |
| oneVPL dispatcher (libvpl) 2.14 | MIT | https://github.com/intel/libvpl |
| nv-codec-headers 12.2 (headers only) | MIT | https://github.com/FFmpeg/nv-codec-headers |

Qt, libva, PipeWire and the other libraries are the distribution's own. The
build recipe is `scripts/packaging/build-ffmpeg-static.sh`.

## Windows packages

| Component | Licence | Source |
|-----------|---------|--------|
| Qt 6 (deployed with `windeployqt`) | LGPL-3.0 | https://download.qt.io/official_releases/qt/ |
| FFmpeg 8.1, trimmed, cross-built with mingw-w64 (`scripts/packaging/windows/build-ffmpeg-mingw.sh`) | GPL-2.0-or-later (as built) | https://github.com/FFmpeg/FFmpeg/tree/n8.1 |
| x264, SVT-AV1 2.3, dav1d 1.5 (linked into the FFmpeg DLLs) | GPL-2.0-or-later / BSD-3-Clause-Clear + AOM patents / BSD-2-Clause | see above |
| AMF and nv-codec-headers (headers only) | MIT | https://github.com/GPUOpen-LibrariesAndSDKs/AMF, https://github.com/FFmpeg/nv-codec-headers |
| opus, OpenSSL (from vcpkg) | BSD-3-Clause / Apache-2.0 | https://github.com/microsoft/vcpkg |

The Rust crates linked in, with their versions, are listed in `Cargo.lock`;
their licences are MIT, Apache-2.0, BSD, ISC, Zlib, Unicode or MPL-2.0.

## Ported code

- `agent/src/keys.rs`: the key table is generated from rdev, the keyboard
  library of RustDesk's client (https://github.com/rustdesk-org/rdev, MIT
  License, Copyright (c) 2020 Nicolas Patry): `src/keycodes/windows.rs` joined
  with `src/keycodes/linux.rs`.
- `agent/src/video/vp9.rs`: the VP9 RTP payloader is ported from pion/rtp
  (https://github.com/pion/rtp, MIT License, Copyright (c) The Pion community).
- `agent/src/bridge.rs`, `agent/src/rtcp_forward.rs`,
  `agent/src/stream_priority.rs`, `agent/src/win_service.rs`: pacing, capture
  re-initialisation, priorities and the Windows service follow Sunshine
  (https://github.com/LizardByte/Sunshine, GPL-3.0, Copyright (c) LizardByte and
  contributors); each place names the function.
- `agent/src/web/page/input.js`: letting held keys go follows moonlight-qt
  (https://github.com/moonlight-stream/moonlight-qt, GPL-3.0) and RustDesk
  (https://github.com/rustdesk/rustdesk, AGPL-3.0); the key table is Lunaris's.

- `agent/src/web/page/xterm.js`, `xterm-unicode11.js`, `xterm.css`: xterm.js 6.0.0
  and its unicode11 addon 0.9.0 (https://github.com/xtermjs/xterm.js, MIT
  License), unchanged but for the source map line; the licences are in
  `xterm-license.txt` beside them.
- `agent/src/web/page/touch.js`, `phone.js`: Lunaris's touch control, which
  follows RustDesk's mobile client (https://github.com/rustdesk/rustdesk,
  AGPL-3.0).

## Hardware encoders and drivers

Hardware encoders (VAAPI, NVENC, AMF, Quick Sync) and NvFBC run in the GPU
vendor's driver, which is not bundled; Lunaris loads those libraries at
runtime.
