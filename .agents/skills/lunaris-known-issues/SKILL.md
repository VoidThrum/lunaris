---
name: lunaris-known-issues
description: >-
  Use when debugging or planning fixes in PhoLink, before reporting a bug as
  new, or when a change touches session start, bitrate, Windows encoders, or
  anything unverified on real hardware.
---

# Known and suspected issues

Remove an entry when it is fixed or disproved. Entries marked **Suspected** were found by code reading — write a failing test first.

| Where | What |
|---|---|
| Windows | Not built or run since the fork (only `approval-channel` was type-checked). The web listener runs as `SYSTEM`. |
| `run_session_logic` | Suspected: awaits session setup and the 1.2 s encoder wait, causing other inbound messages to wait (session ends do not). |
| `lunaris-media` Linux audio | Falls back to the default ALSA input (the microphone): blocked by `ALSA_CONFIG_PATH=/dev/null` in `agent::run`. Keep this guard. |
| `media` `drm_service/auth.rs` | The capture service (`root`) cannot reliably distinguish the agent from another process of the same user (`LD_PRELOAD` can be wiped from environ, sockets kept across `exec`, or code injected beforehand), allowing screen capture on Wayland without the portal. Off by default since 0.9.7. |
| `media` `drm_service/producer.rs` | Suspected: refused clients consume the 4 slots, so any local user can exhaust them. |
| `lunaris-media` `windows_nvenc.rs` | Suspected: requested bitrate never reaches the encoder. |
| `lunaris-media` `windows_qsv.rs` | Suspected: bitrate halved, `i16` overflow, may fail to initialize. |
| `lunaris-media` `WindowsAutoEncoder` | Suspected: no software fallback (the page receives `Failed`). |
| `lunaris-media` `FfmpegEncoder` | AMF ignores bitrate changes; VAAPI reopens the encoder on each bitrate change. |
| New stream | Suspected: on slow machines (GitHub Actions, x264) startup often takes an extra second, as if the first DTLS packet arrived too early and was retransmitted after 1 s. Not observed with NVENC locally (30/30). |
| `media_addresses` | More than ~10 concurrent sessions may allocate ports outside 6869-6888. |
| `net.rs` `peer_allowed` | Public IPv6 addresses on the host's own subnet are refused. |
| Release workflow | `vcpkg` (Opus, OpenSSL) and Chocolatey packages are not pinned; FFmpeg and its components are pinned by commit. |
| `Access::revoke` | A failed disk write is reported, but the revoked device reappears after a restart. |
| Page on GitHub Pages | Firefox 158 refuses the connection (root cause unknown); Safari has not been tested. |
| `firewall.rs` | Offered until completed from the window once, even when the ports are already open. |
| `manage.rs`, NSIS finish page | Never executed on a real Windows machine. |
| Multi-user sign-in | One shared password for all paired devices on a computer. |

## Not measured on real hardware

Wi-Fi and VPN, Wayland, AMD and Intel encoders, and hardware decoding in the browser.
