---
name: lunaris-release-security
description: >-
  Use before touching who gets into PhoLink — agent/src/web, approval,
  approval-channel, tls.rs, control commands — or the updater, signing keys,
  packages, firewall rules, the build workflow, or before publishing a release.
---

# Security rules

Nobody gets in merely by knowing the address or the password. Access requires **both** a device paired at the computer **and** the password (or a locally allowed per-device passkey within 30 days of a password sign-in).

| Invariant | Where |
|---|---|
| Signature verified before password: strangers never reach Argon2 and cannot lock out a paired device | `Access::login` |
| Every attempt is counted before it is checked (concurrent attempts count too) | `pair`, `login` |
| Single uniform refusal for all auth failures | `Denied` |
| Unreadable access file: start no listener, never fall back to an empty device list | `Access::open` |
| Fingerprint compared in the agent before a pairing code exists | `control::answer`, `fingerprint_matches` |
| Pairing link: one secret per address, single-use; never on a LAN before the fingerprint is compared (comparing afterwards lets a MITM steal the secret and step aside) | `open_link`, `pair_link`, `control::answer` |
| GitHub Pages pairing link: secret is accepted only over `direct.rs` (where the browser verified the cert), never by the served page | `open_direct`, `pair_direct` |
| `direct.rs`: allow only `PAGE_ORIGIN`; a connection ends with its slot (`Held`); small windows, few streams; never use `wtransport` in the binary (panics on socket errors) | `connection`, `Certs::server` |
| A link without a secret only updates a paired computer's address after the browser reaches it with a known certificate | `newAddress`, `Request::Address` |
| Chat: only the controlling browser sends and receives; plain text only, rendered as text, bounded and rate-limited, in memory only | `chat.rs`, `Controller::tell` |
| Link pairing via PhoLink's page: host commits to its nonce, receives the browser's nonce, reveals its own; verification digits and `bind` cover key, secret, named certificates, and both nonces; all later signatures include `bind` | `pair_begin`, `pair_reveal`, `bind.js` |
| A token of PhoLink's page is never a cookie | `Access::served` |
| Revoked access terminates immediately and retries persistence until written | `forget`, `save_again` |
| Input ends with control: input queues are closed by the controller, not by stream EOF; all queues are bounded | `queue.rs` |
| Wake: only the controlling viewer, or any signed-in device while nobody controls; sends Shift + 1 px at most once per second, and notifies the person at the computer | `wake.rs`, `Controller` |
| Program output cannot stall or freeze the browser page | `guard.js` |
| Nobody is controlled silently: notified at session start and every 15 minutes with the controlling address, via PhoLink's own banner (counted only once drawn, since desktops silently drop notifications) and a blinking tray icon — or directly by the Linux agent when no window runs | `remind.rs`, `remind` in `Main.qml` |
| Browser terminal: off per device, enabled locally only while nobody is in control; only the controlling connection opens, types, and reads; while the person here is prompted, viewer input is held (`InputHeld`); closing kills everything it started (dedicated cgroup where allowed, otherwise session ID + random `PHOLINK_TERMINAL` tracked in `terminal.json`), non-blocking, and kills nothing else; never root; never logged; treat terminal output as hostile to the window | `terminal.rs`, `shell.rs` |
| An unreadable certificate file is never silently replaced | `Certs::open` |
| The administrator window loads nothing named by the user's environment | `manage::prepare` |
| VPN trust comes from Tailscale: an owned, untagged, unshared device that does not route for others (IP addresses alone prove nothing) | `over_vpn`, `same_person` |
| Link ticket: valid only over VPN or `direct.rs`; bound to that device and request, single-use, 1-minute lifetime | `login` |
| GitHub Pages session belongs to its device: resuming requires both the token AND a key signature | `Access::resume`, `proof` in `way.js` |
| Passkey: allowed per device locally only while nobody controls; stands in for the password alongside the device key for 30 days from password sign-in; first passkey is kept and others refused until re-allowed; anything ending sessions revokes it | `passkey.rs`, `Access::login`, `forget` |
| Session termination closes the connection immediately without waiting for the browser or inbound queue | `session_ends`, `Controller::attach` |
| View-only devices: flag in memory, separate `watchers` list on disk so older versions reject them; decided per connection before reading anything (`Controller::looks`, `may_act`), unknown connections may do nothing; bridge receives no input queue, clipboard, commands, or sound; never under-reported | `Stored::apart`, `look_only` (`access.rs`, `lib.rs`), `setup_bridge_session`, `Controller::watched` |
| Wake-on-LAN: off until enabled locally while nobody controls; browser sends MAC addresses only, host sends packets to its own private-network broadcast addresses; forbidden for view-only devices | `wol.rs`, `wake_other` |
| File receive: off per device, enabled only while nobody controls; every file requires mouse-only approval while viewer input is held; re-checked at start, each chunk, and before final rename; every filesystem op relative to an open directory FD, no symlinks, no overwrites, mode `0600`; one-way only | `files.rs`, `inbox.rs`, `ApprovalDialog` (`careful`) |
| Approval yes applies only to the specific holder asked about; one prompt at a time, with back-off | `may_ask`, `claim` |
| Service management: administrators only; the desktop user gets reduced status (who is in control and from where, not the device list) | `allowed_at_screen`, `at_screen`, `ADMIN_PIPE_NAME` |
| ICE candidates are rewritten from scratch; SDPs carry no candidates | `candidate_of`, `sdp_of` |
| Serve only LAN and VPN addresses, this computer's `Host`, and the page's `Origin` | `net.rs`, `check` |
| Never capture the microphone; never use STUN | `agent::run`, `bridge.rs` |
| Nothing sent by a browser may panic (release builds use `panic = "abort"`) | `no_packet_panics` |

## Adding a new security guard

1. Write the test first.
2. Temporarily remove the guard once and confirm the test fails.
3. Audit what the unit test cannot prove: ordering, queues, concurrent requests, alternate entry points (`direct.rs` vs `listener.rs`), and other callers. Most bugs found in PhoLink have been of that kind.

## The page on GitHub Pages

Trusted by every user who pairs by link, across all released PhoLink versions. Any push to `main` touching `agent/src/web/page/` publishes immediately:
- Maintain backwards compatibility with every released version (`direct.rs` `Ask` ops, link format, `readLink`).
- Load zero external resources and preserve strict CSP.
- Never leak anything to GitHub (keep secrets in the URL fragment `#...`).
- The Pages origin is shared across the account: keep no other pages on that origin.

## Release checklist

- **No signing key in repo**: `PLACEHOLDER_PUBLIC_KEY` in `updater/src/verify.rs` disables update installation. Never restore the upstream project's key. The user generates the private key outside the repo; an agent must never read it (`docs/release-signing.md`).
- Release workflow runs manually; pushing tag `v<version>` also publishes using notes from `docs/releases/`. Push tags only when the user asks.
- Firewall rules in packages: only TCP `6868` and UDP `6868-6888` (on Windows, private and domain profiles only).
- `git grep -n "collyn/lunaris"`: must appear only in credits, notices, and `lunaris-media`.
- `GPL-3.0-or-later`: keep `LICENSE`, credits, and notices intact.
