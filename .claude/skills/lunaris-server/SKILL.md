---
name: lunaris-server
description: Use when working on the Lunaris Mini server - sign-in, JWT, two-factor, groups, install tokens, link tickets, gateway, TURN relay, HTTPS, CORS, setup, backup, sources, SQLite, WebSocket queues or environment variables.
---

# Server

`run_server` (lib.rs) order: sign-in key check, pending restore, `init_db`, setup code, agent token, TURN, saved links, gateway, routes, HTTP (8090) and HTTPS (8443). Connections and messages: lunaris-architecture flows.md. Adding routes, columns, messages: lunaris-recipes.

## Secrets

| Secret | Kept as | Life |
|---|---|---|
| Account password | bcrypt; new ones 10 characters to 71 bytes | hashing off the async workers: `hash_password_blocking` |
| Sign-in (JWT) | `jwt_secret.txt` | 7 days; `ver` must equal `token_version` |
| Link ticket `lct_` | SHA-256 | 60 s, once; becomes a 12 h token for one host or source (`create_host_jwt`) |
| Install token `lit_` | SHA-256, and the text since 0.8.4 (to show its command again) | expiry, uses |
| Agent key | SHA-256 in `hosts.agent_key_hash` | until reset |
| Agent token | `server_token.txt` | shared; a keyless newcomer cannot replace a live agent |
| 2FA secret | ChaCha20-Poly1305 with `mfa_key.txt` | losing the file ends all 2FA |
| Address password | plain in `address_hosts` (needed to reconnect) | backups hold it |
| Setup code | SHA-256; text in `setup_code.txt` | until the first account |
| TURN credentials | HMAC, a new name for each session | 2 h |

Compare with `security::ct_eq`; write files with `paths::write_private`; never log one.

## Modules

| File | Remember |
|---|---|
| `queue.rs` | 1024 messages; a full queue closes the connection. Use it for every socket |
| `security.rs` | `FailureLimiter`: `try_begin` BEFORE the first await, then `succeed` or `fail`. Client addresses behind proxies only from `LUNARIS_TRUSTED_PROXIES` |
| `mfa.rs` | a code is accepted once (`last_step`); the pending token is not a JWT |
| `turn.rs` | never relays to loopback, link-local or the server itself |
| `sources.rs` | fields pass through once, neither stored nor logged; `shown_values` filters again. Changing is for administrators; `pending` requests time out |
| `gateway.rs` | child `lunaris-agent --bridge-only`; constants duplicated from `bridge_agent.rs` (the server does not link the agent) |
| `install.rs` | `render` fills the scripts; a new `@@NAME@@` needs the test that none is left |
| `backup.rs`, `import.rs`, `takeover.rs` | keep what was there as `*.before-import-<time>`; a database is replaced only while no server has it open |
| `win_acl.rs` | same SDDL as `secure_data_dir` in agent `win_service.rs`: change both |
| `web.rs` | embeds `web/dist`; `LUNARIS_WEB_DIR` serves from disk |

Pages carry a CSP (`CONTENT_SECURITY_POLICY`): no inline scripts, no other origins. CORS: a debug build allows every origin, a release build only the same host and `LUNARIS_CORS_ORIGINS`: test CORS in release.

Adding a variable: grep `LUNARIS_` first; documented in README and the service's `/etc/lunaris/server.env`.

Tests: `security::tests::test_db()` makes a database; state with `SignalingState::new(db, token, None)`.
