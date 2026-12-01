---
name: lunaris-known-issues
description: Use when debugging or planning fixes in PhoLink, before reporting a bug as new, or when a change touches session start, bitrate, Windows encoders or anything not verified on real hardware.
---

# Known and suspected issues

Remove an entry when it is fixed or disproved. "Suspected": found by reading, write the failing test first.

| Where | What |
|---|---|
| Windows | Not built or run since the fork (only `approval-channel` was type-checked). The web listener runs as SYSTEM |
| `run_session_logic` | Suspected: awaits session set-up and the 1.2 s encoder wait, other messages wait (ends do not) |
| lunaris-media Linux audio | Falls back to the default ALSA input, the microphone: closed by `ALSA_CONFIG_PATH=/dev/null` in `agent::run`. Keep it |
| `media` drm_service/auth.rs | The capture service (root) cannot tell the agent from another program of the same user: `LD_PRELOAD` can be wiped from environ, a socket kept over exec, code injected before. Lets such a program see the screen on Wayland without the portal. Needs the user's decision (off by default, or another design) |
| `media` drm_service/producer.rs | Suspected: refused clients take the four places, any local user can fill them |
| lunaris-media `windows_nvenc.rs` | Suspected: the asked bitrate never reaches the encoder |
| lunaris-media `windows_qsv.rs` | Suspected: bitrate halved, i16 overflow, may never initialise |
| lunaris-media `WindowsAutoEncoder` | Suspected: no software fallback (the page is told: `Failed`) |
| lunaris-media `FfmpegEncoder` | AMF ignores bitrate changes; VAAPI reopens the encoder at each |
| new stream | Suspected: on a slow machine (GitHub's, x264) it often takes a second more, as if the first DTLS packet came too early and was sent again after 1 s. Not seen with NVENC here (30 of 30) |
| `media_addresses` | More than about ten sessions at once: ports outside 6869-6888 |
| `net.rs` `peer_allowed` | Public IPv6 of the own subnet is refused |
| workflow | vcpkg (opus, OpenSSL) and choco packages are not pinned; FFmpeg and what is in it are, by commit |
| `Access::revoke` | A failed write is reported, but the device is back after a restart |
| page on GitHub | Firefox 158 refuses the connection (not found out why); Safari not tried |
| firewall.rs | Offered until done from the window once, also when the ports are open already |
| manage.rs, NSIS finish page | Never run on a real Windows |
| sign-in at one computer by several people | One password for all devices |

Not measured: Wi-Fi and VPN, Wayland, AMD and Intel encoders, hardware decoding in the browser.
