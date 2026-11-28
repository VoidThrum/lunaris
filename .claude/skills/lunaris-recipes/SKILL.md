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

In `common/src/lib.rs`. A field: `Option<T>` with `#[serde(default, skip_serializing_if = "Option::is_none")]`; handle `None` as an old peer. A variant: old peers drop it, so the asker needs a timeout and an "agent too old" answer (pattern: `ask` in `host_settings.rs`). There is no protocol version number. Update: round-trip test in common, every `match` (server `signaling.rs`, `links.rs`; agent `lib.rs`, `direct.rs`), both viewers when it is signaling.

## Mouse and keyboard

```
web StreamPlayer.tsx (DataView on mouse_absolute / mouse_reliable / keyboard)
client-qml src/input.rs (InputSenders)
   -> agent bridge.rs data channel, or serve_webtransport_input
   -> InboundPacket::deserialize (agent/src/input.rs)
   -> process_mouse_input_batch -> coalesce_mouse_input -> handle_inbound_packet   (all in agent/src/bridge.rs)
   -> crate::game_mouse (agent/src/game_mouse/, called from handle_inbound_packet) and lunaris_media InputInjector -> OS
```

A source (RDP, VNC, ...) leaves in bridge.rs to `connector::media::ViewerInput`; a RustDesk viewer uses `agent/src/rustdesk/input.rs`. Neither is the native path. The byte layout is a contract of three places: web, client-qml, `InboundPacket::deserialize`. Held keys must be let go when a session ends.

## Route

`server/src/lib.rs` `.route(...)`; administrator handlers take `AdminUser` from `auth.rs`. A route about a computer also checks that this user may use it (`security.rs`). Answers with secrets are not stored (`not_stored` in `host_settings.rs`). Test refusal as well as success.

## Database

`server/src/db.rs`: existing databases must upgrade in place; add, do not rewrite. Check `backup.rs` and `import.rs`.

## Web text

English is the key: `t('...')`, translations in `web/src/i18n.ts` and, for the native client, `client-qml/qml/I18n.qml`.
