---
name: lunaris-recipes
description: Use when adding or changing an agent setting, a server-agent or signaling message, a data channel, mouse or keyboard input, an HTTP route, a database column or web text in Lunaris Mini.
---

# Recipes

Symbols, not line numbers: ask CodeGraph for them.

## Agent setting changeable from the web

1. `common/src/lib.rs`: field in `AgentSettingsMsg` (`#[serde(default)]`) and `Option` in `AgentSettingsChange` (`default, skip_serializing_if`); limits in `settings_change_error`.
2. `agent/src/pairing.rs`: `AgentConfig` field with a serde default, so old config files load.
3. `agent/src/settings.rs`: `view`, `apply_change`; a refusal in `remote_widening` if it gives remote people more.
4. `agent/src/cli.rs`: `SettingKey`, `set`, `status`.
5. `server/src/host_settings.rs`: **REQUIRED** add the name to `CHANGE_FIELDS` and its array length. Without it PUT answers 400 "Unknown setting", although everything compiles.
6. `web/src/computerSettings.ts` (type and `CHANGEABLE`), `components/ComputerSettingsDialog.tsx`, `i18n.ts`, `web/tests/computerSettings.test.ts`.
7. Use the setting in the agent; check that `run_agent` restarting its local parts applies it.

Never settable from the server: `allow_server_settings`/`remote_changes`, `allow_server_update`, `allow_legacy_plain_direct`. Not widened from it: `file_access` beyond home, `server_sessions` ask to trusted. Over a link by address also not: direct access off, its port, a new password. The password has its own request and is never in `AgentSettingsMsg`.

## Message field or variant

In `common/src/lib.rs`. A field: `Option<T>` with `#[serde(default, skip_serializing_if = "Option::is_none")]`; handle `None` as an old peer. A variant: old peers drop it, so the asker needs a timeout and an "agent too old" answer (pattern: `ask` in `host_settings.rs`). There is no protocol version number. Round-trip test in common.

A field of `RequestSession` is copied by hand in three places, and one forgotten is lost without a compile error where `..` is used: `handle_client_signaling` (server), `from_direct_client` (agent hub.rs), `run_session_logic` (agent lib.rs). Also both viewers.

A new `SignalingMessage` variant. The compiler finds only `target_of` and `with_target` (hub.rs). These end in `_ =>` and stay silent:

| Where | Forgotten means |
|---|---|
| server `addressed_host` | **no access check**: any user reaches any computer |
| server `client_may_address` | a link token does more than its one source |
| server `agent_reply_target` | an agent writes to other users' connections |
| server `oversized_client_message` | no size limit |
| server `handle_client_signaling`, `handle_agent_signaling` | dropped |
| agent `approval::kind_of` and `allowed_before_approval`; direct.rs `approval_kind`, `query_kind`, `Kinds::covers` | passes without the person, or never |
| agent `from_direct_client` | direct clients cannot send it |
| agent `run_session_logic` | dropped |

An agent capability is announced in two places: the `/ws/agent` query (`AgentParams`) and `AgentMessage::Register` (agents added by address). `AgentMessage` and `ServerToAgentMessage` are received in `connect_server_once` AND `serve_link` (agent), `agent_message` (server). An unaddressed message (`target_of` is None) is dropped by `serve_link`.

## Mouse and keyboard

```
web StreamPlayer.tsx (DataView on mouse_absolute / mouse_reliable / keyboard)
client-qml src/input.rs (InputSenders)
   -> agent bridge.rs data channel, or serve_webtransport_input
   -> InboundPacket::deserialize (agent/src/input.rs)
   -> process_mouse_input_batch -> coalesce_mouse_input -> handle_inbound_packet   (all in agent/src/bridge.rs)
   -> crate::game_mouse (agent/src/game_mouse/, called from handle_inbound_packet) and lunaris_media InputInjector -> OS
```

A source (RDP, VNC, ...) leaves in bridge.rs to `connector::media::ViewerInput`; a RustDesk viewer uses `agent/src/rustdesk/input.rs`. Neither is the native path. The byte layout is a contract of three places: web, client-qml, `InboundPacket::deserialize`. Keys are let go when a session ends (`HeldKeys`); mouse buttons are not tracked. `LUNARIS_HIDE_HOST_CURSOR` is process-wide: one viewer changes it for all.

## Route

`server/src/lib.rs` `.route(...)`. Extractors in `auth.rs`: `AdminUser`, or `AuthenticatedUser` (both read role and state from the database, and refuse link tokens). `AuthenticatedUser` says nothing about computers: call `security::may_use_host` in the handler. Answers with secrets are not stored (`not_stored` in `host_settings.rs`). Test refusal as well as success.

After changing who may use what: `signaling::end_sessions_without_access`. After a password or two-factor change: `auth::revoke_sessions`.

## Database

`server/src/db.rs` `init_db` runs at every start, without version numbers: `CREATE TABLE IF NOT EXISTS`, and a column by `pragma_table_info` then `ALTER TABLE ADD COLUMN` (nullable or with a default). Backup and import copy the whole database: a column or table needs nothing there. A new key FILE in the data folder does: `KEY_FILES` in `import.rs` (backup uses it too).

## Web text

English is the key: `t('...')`, translations in `web/src/i18n.ts` and, for the native client, `client-qml/qml/I18n.qml`.
