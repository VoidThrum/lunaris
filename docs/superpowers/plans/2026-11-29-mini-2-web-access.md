# Mini 2: the agent's own web listener and access control - Implementation Plan

> **For agentic workers:** execute inline with superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** `https://<ip>:6868` is served by the agent; nothing but pairing and sign-in is reachable without a paired device AND the password.

**Architecture:** `agent/src/web/`: `net.rs` (who may connect, Host, Origin), `access.rs` (devices, password, pairing, nonces, sessions; no I/O but its file), `listener.rs` (TLS, HTTP, WebSocket), `control.rs` (local socket), `page/` (static files). The old direct listener and the connection to a server are no longer started.

**Tech Stack:** axum 0.8, hyper, tokio-rustls, ring (P-256), argon2.

**Spec:** `docs/superpowers/specs/2026-11-29-lunaris-mini-design.md`, section "Bảo mật".

## Global Constraints

- Port 6868, TLS only. Peers: loopback, RFC 1918, 169.254/16, 100.64/10, fc00::/7, fe80::/10.
- Pairing code 8 characters, 120 s, once, 5 wrong tries close it; approved at the computer; check number of 6 digits on both sides.
- Password at least 12 characters, Argon2id; session cookie `__Host-lm`, Secure, HttpOnly, SameSite=Strict, 30 min idle, 12 h at most.
- Order at sign-in: signature, then password. Strangers cause no Argon2 run and cannot lock a paired device.
- Same answer for every refusal: 401 `{"error":"denied"}`.
- Unreadable access file: the listener does not start (never reset).
- No STUN, no WebTransport endpoint, no files, no chat.

## Review Focus

- Two sign-ins at once with one nonce: one succeeds.
- Wrong passwords sent in parallel: all counted.
- Device revoked or password changed while a WebSocket is open: closed, stream ended.
- A connection that sends nothing, or half a header: dropped after 10 s.
- Pairing approved after the code expired or was replaced: refused.

### Tasks

- [x] 1 `net.rs` with tests. [x] 2 `access.rs` with tests. [x] 3 `listener.rs`, `page/`, attack tests over real TLS. [x] 4 `control.rs`, CLI `pair`, `devices`, `revoke`, `password`. [x] 5 wire into `run_agent`, old listeners off; browser check; commit.

## Result

Every guard was removed once (59 mutations) and a test failed for each. Checked in Chrome: pairing, sign-in, wrong password, reload, revocation.

Left for later plans: Windows has no control channel yet, so nothing can be paired there (plan 4/6); a second device is told "busy" instead of asking the person here (plan 4); public IPv6 of the own subnet is refused; no screen yet, only the list of displays (plan 3).

A review after the first commit found three design mistakes no such test could show, since fixed: ending a session waited in the queue the browser fills; the number to compare was sent to the browser; settings that no longer act were accepted. Because whoever sits in between also controls the page, `pair` now asks for the certificate's fingerprint, from the browser's own window, before it gives a code out.
