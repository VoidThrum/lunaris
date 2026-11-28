# Connectors

`connector/mod.rs`: trait `Connector` (`describe`, `connect`, `open_files`, `setup`), `Event` up, `Command` down. `builtin()` is the only registry; `find` falls back to an external program (`process.rs`). The agent does not transcode: RDP and VNC encode their pixels through `raw_video.rs`; Sunshine and RustDesk pass video on.

Forms, names and lists in server and web come from `describe()`, so most of their code names no connector. Strings still to grep: web `computerCards.ts`, `typeLogos.ts`, `i18n.ts`; QML `I18n.qml`.

## What removing one breaks (found by reading; confirm by building)

| Remove | Used from elsewhere |
|---|---|
| `connector/sunshine` | `client-qml/src/input.rs` uses `sunshine::keymap::vk_of_position` (keyboard of the NATIVE CLIENT): move it first |
| `connector/rustdesk.rs` | RDP and VNC `round_trip_ms` use `tcp_round_trip_us`: move it first. Tests in `rustdesk/session.rs` |
| `connector/rustdesk_files.rs` | tests in `agent/src/files.rs` |
| `agent/src/rustdesk/` | both RustDesk connector files; `settings.rs` (`DEFAULT_PORT`); `lib.rs start_local_services`; `build.rs` and `proto/` |
| `connector/keys.rs` | native keyboard (`linux_position_of_unmapped_vk` in bridge.rs): keep |
| `connector/files.rs` | native file transfer imports its types: keep |

Order: shared helpers out, Sunshine, RustDesk connectors, then the RustDesk host.

- `AgentConfig.rustdesk_port` and the `rustdesk_*` settings fields stay readable: old configs and old servers send them.
- A saved source whose connector is gone must give `SourceStatus` "failed", and still be listable and removable.
- The helpers moved from RustDesk may be ported AGPL code: check before keeping (lunaris-release-security).
- `client-qml` depends on the agent crate (`agent::direct::connect`): build it after every step.
