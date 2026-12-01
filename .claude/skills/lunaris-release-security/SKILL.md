---
name: lunaris-release-security
description: Use when touching who gets into PhoLink - agent/src/web, approval, approval-channel, tls, control commands - or the updater, signing keys, packages, firewall rules, the build workflow, or before publishing a release.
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
| A link for the page on GitHub: its secret is taken over `direct.rs` only (the browser checked the certificate there), never by the served page | `open_direct`, `pair_direct` |
| `direct.rs`: only `PAGE_ORIGIN`; a connection ends with its place (`Held`); small windows, few streams; no wtransport in the program (it panics on socket errors) | `connection`, `Certs::server` |
| A link without a secret changes only where a paired computer is, after the browser reached it there with a certificate it knew | `newAddress`, `Request::Address` |
| The chat: only the browser in control writes and is written to; text only, shown as text, bounded and rate limited, in memory only | `chat.rs`, `Controller::tell` |
| Pairing by a link of PhoLink's page: this computer commits to its number, hears the browser's, tells its own; digits and `bind` are of key, secret, certificates named and both numbers. All that is signed later has `bind` in it | `pair_begin`, `pair_reveal`, `bind.js` |
| A token of PhoLink's page is no cookie | `Access::served` |
| What was taken back ends at once, and is written again until it is | `forget`, `save_again` |
| Input ends with control: queues are closed by the controller, not by the stream's end; all queues are bounded | `queue.rs` |
| Wake: only who is in control, or anybody signed in while nobody is; Shift and one pixel, once a second, told to the person here | `wake.rs`, `Controller` |
| What programs print cannot hold the page up | `guard.js` |
| Nobody is controlled without knowing: told at the start and every 15 minutes, with the address of the connection in control; by a banner of our own that counts once it was drawn (desktops drop notifications without a word) and a blinking tray icon, or on Linux by the agent where no window runs | `remind.rs`, `remind` in `Main.qml` |
| The terminal: off per device, raised here only while nobody is in control; only the connection in control opens, types and sees; while the person here is asked, the viewer presses nothing (`InputHeld`); its end kills what it started (a cgroup of its own where the system lets us; else session id and a random `PHOLINK_TERMINAL`, noted in `terminal.json`), never blocking, and nothing else; never root; nothing logged; what programs print is hostile to the window | `terminal.rs`, `shell.rs` |
| A certificate file that cannot be read is not replaced | `Certs::open` |
| The administrator's window loads nothing the user's environment names | `manage::prepare` |
| The VPN is what Tailscale says: an own, untagged, unshared device that routes for nobody. Addresses prove nothing | `over_vpn`, `same_person` |
| The ticket of a link: only over the VPN or `direct.rs`; that device, that request, once, a minute | `login` |
| A session of the page on GitHub is its device's: coming back takes the token AND a signature by the key | `Access::resume`, `proof` in way.js |
| A passkey: allowed per device here, only while nobody is in control; stands in for the password beside the device's key, 30 days from the password; the first one is kept, another refused until it is allowed anew; what ends sessions ends it | `passkey.rs`, `Access::login`, `forget` |
| Ending closes the connection, and does not wait for the browser or the queue | `session_ends`, `Controller::attach` |
| A device that may only look: in memory a flag, in the file a list of its own (`watchers`) so that an older program refuses it; decided per connection before anything of it is heard (`Controller::looks`, `may_act`), an unknown connection may nothing; the bridge gets no input queue, no clipboard, no commands, no sound; never told as less than it was | `Stored::apart`, `look_only` (access.rs, lib.rs), `setup_bridge_session`, `Controller::watched` |
| Waking others: off until turned on here while nobody controls; the browser names hardware addresses only, where the packet goes is the broadcast address of this computer's own private networks; not for who only looks | `wol.rs`, `wake_other` |
| Receiving a file: off per device, raised only while nobody controls; each one asked about with the mouse only, input held meanwhile; looked at again at the start, at every part and before it gets its name; every step in the folder relative to an open descriptor, no links, no overwriting, 0600; one way | `files.rs`, `inbox.rs`, ApprovalDialog `careful` |
| A yes counts for the holder it was asked about; one question at a time, back-off | `may_ask`, `claim` |
| A service's management: administrators only; the screen's user gets a reduced status (who is in control and from where, not which devices there are) | `allowed_at_screen`, `at_screen`, `ADMIN_PIPE_NAME` |
| Candidates are written anew; an SDP carries none | `candidate_of`, `sdp_of` |
| Only LAN and VPN addresses, this computer's `Host`, the page's `Origin` | `net.rs`, `check` |
| Never the microphone, STUN | `agent::run`, `bridge.rs` |
| Nothing a browser sends may panic (release builds abort) | `no_packet_panics` |

## A new guard

Write the test, then remove the guard once and see the test fail. Then think about what no such test shows: order, queues, two at once, the other way in, who else can call it. Most mistakes found here were of that kind.

## The page on GitHub

It is trusted by everybody who pairs by link, whatever version of PhoLink they have. A push to main that touches `agent/src/web/page` publishes it at once: it must keep speaking to every released version (operations in `direct.rs` `Ask`, what a link says, `readLink`), load nothing from elsewhere, keep its CSP, and send GitHub nothing (what is after `#` stays). The origin is shared with every other Pages site of the account: put no other page there.

## Release

- There is no signing key: `PLACEHOLDER_PUBLIC_KEY` in `updater/src/verify.rs`, nothing installs an update. Never restore the original project's key. The user makes the private key, outside the repository; an agent never reads it (docs/release-signing.md).
- The workflow builds by hand; a tag `v<version>` also publishes, with notes from `docs/releases/`. Push a tag only when the user asks.
- Packages: only TCP 6868 and UDP 6868-6888, on Windows for private and domain networks.
- `git grep -n "collyn/lunaris"`: credits, notices and `lunaris-media` only.
- GPL-3.0-or-later: keep LICENSE, credits, notices.
