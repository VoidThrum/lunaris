# Flows

From reading the code at Lunaris 0.8.10. Line numbers change: use the names.

## Connecting

1. Agent: `run_agent` -> `run_server_connection` -> `connect_server_once` (`/ws/agent`). Server: `admit_agent` (agent token, or install token, or key alone), `check_agent_key`; the first key of a host id is kept. Gateway and by-address ids are refused there (`reserved_agent_id`).
2. Viewer: `/ws/client` with a JWT (`client_ws_handler`, `check_session`). Every message: `ClientLimits::admit`, then `client_may_address`.
3. `RequestSession` -> server -> `IncomingSession` (`client_id` is the viewer's CONNECTION id, not the user) -> `ServerGate::pass` (asks the person when `server_sessions = ask`) -> `run_session_logic` -> `setup_bridge_session`.
4. The AGENT makes the SDP offer and creates every data channel; the viewer answers. The session is stored before the offer is sent.
5. Replies: session logic -> `Hub::route` -> direct client, or server link, or the server. The server rewrites the target to the host id.

By address: server `links.rs connect_once` -> agent `serve_link`. TLS, SPAKE2; certificate pinned once v2 was offered, then v1 is refused. `link_may_register` keeps it from taking another computer's id. Link client ids are `link-<uuid>/<client>`. Direct without a server: `serve_client`.

`run_session_logic` handles one message at a time and awaits session set-up: something slow there delays every viewer. It also sleeps up to 1.2 s after the last stream stopped (the encoder is let go).

A settings change drops and restarts `run_session_logic` and the listeners (sessions end); the server connection stays, and so do links still admitted under the new settings (`Links::keep_admitted`).

## Picture, sound, input

- `media_hub::join`: one pipeline per display id. A joining viewer gets the RUNNING size, rate and codec, not what it asked for; if it cannot decode them, a pipeline of its own. Bitrate, rate and limit: the lowest any viewer asks for.
- A connector's source is shown alone: it ends the other sessions, and they end it (its state is process-wide statics in `connector/media.rs`).
- Codec fallbacks in `setup_bridge_session`: no hardware H.265/AV1 -> H.264; 4:4:4 is H.264 only. Only the chosen codec is offered.
- Pipeline -> `media_event_task` -> channel of 4 frames -> packager -> "rtp-writer" thread (pacing). A dropped frame must ask for a key frame.
- REMB changes the bitrate slowly on purpose; PLI gives at most one key frame per second. FlexFEC only with `LUNARIS_FEC=1`.
- Input runs on two OS threads (mouse, keyboard), which end when every sender is dropped. A kept clone of `input_tx` keeps keys held. Input over WebTransport is authenticated by token (`authenticate_webtransport`).
- Files: an own WebSocket and WebRTC connection (`files.rs`), independent of the stream.

## Who may do what

| Layer | Where |
|---|---|
| Account, password, 2FA | `auth.rs`, `mfa.rs`; JWT has `ver`, compared with `token_version` |
| Link token: one host, one source, WebSocket only | `Claims.host`, `client_scopes` |
| User to computer (groups; admin all; fails closed) | `security::host_access` |
| Person at the computer | `ServerGate`, direct.rs `Conn::ask`; screen and files are asked separately |
| Server to computer's settings | agent `settings.rs` |

## Locks (server signaling.rs)

`agent_connections` before `agents`. std locks: never held across `.await`. In the agent: `media_hub::SHARED` before a pipeline (`stop` uses `try_lock`).
