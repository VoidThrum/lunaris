---
name: lunaris-release-security
description: Use when touching who gets into Lunaris Mini - agent/src/web, approval, approval-channel, tls, control commands - or the updater, signing keys, packages, firewall rules, the build workflow, or before publishing a release.
---

# Security rules

Nobody gets in by knowing the address, or by knowing the password. A device paired at the computer AND the password.

| Rule | Where |
|---|---|
| Signature before password: strangers never reach Argon2 and lock no paired device out | `Access::login` |
| A try is counted before it is checked (tries sent at once count too) | `pair`, `login` |
| One refusal for everything | `Denied` |
| An unreadable access file: no listener, never an empty one | `Access::open` |
| Fingerprint compared in the agent before a code exists | `control::answer`, `fingerprint_matches` |
| A link: a secret for each address, one use; none on a LAN before the fingerprint was compared (comparing it afterwards proves nothing: whoever is in between takes the secret, then steps aside) | `open_link`, `pair_link`, `control::answer` |
| The VPN is what Tailscale says: an own, untagged, unshared device that routes for nobody. Addresses prove nothing | `over_vpn`, `same_person` |
| The ticket of a link: only over the VPN; that device, that request, once, a minute | `login` |
| Ending closes the connection, and does not wait for the browser or the queue | `session_ends`, `Controller::attach` |
| A yes counts for the holder it was asked about; one question at a time, back-off | `may_ask`, `claim` |
| A service's management: administrators only; the screen's user gets a reduced status | `allowed_at_screen`, `at_screen`, `ADMIN_PIPE_NAME` |
| Candidates are written anew; an SDP carries none | `candidate_of`, `sdp_of` |
| Only LAN and VPN addresses, this computer's `Host`, the page's `Origin` | `net.rs`, `check` |
| Never the microphone, files, STUN, WebTransport | `agent::run`, `bridge.rs` |
| Nothing a browser sends may panic (release builds abort) | `no_packet_panics` |

## A new guard

Write the test, then remove the guard once and see the test fail. Then think about what no such test shows: order, queues, two at once, the other way in, who else can call it. Most mistakes found here were of that kind.

## Release

- There is no signing key: `PLACEHOLDER_PUBLIC_KEY` in `updater/src/verify.rs`, nothing installs an update. Never restore the original project's key. The user makes the private key, outside the repository; an agent never reads it (docs/release-signing.md).
- The workflow builds by hand; a tag `v<version>` also publishes, with notes from `docs/releases/`. Push a tag only when the user asks.
- Packages: only TCP 6868 and UDP 6869-6888, on Windows for private and domain networks.
- `git grep -n "collyn/lunaris"`: credits, notices and `lunaris-media` only.
- GPL-3.0-or-later: keep LICENSE, credits, notices.
