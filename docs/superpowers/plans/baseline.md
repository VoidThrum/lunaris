# Baseline before the cuts (2026-11-29, Mint 22.3, rustc 1.97.1, static FFmpeg 8.1)

Agent, isolated (own HOME, no display, no D-Bus): 558 tests, 548 passed, 1 failed, 9 ignored.
Failed: `rustdesk::files::tests::nothing_outside_the_allowed_folder_is_reached` (expects that the parent of its temp folder holds no `x` or `ra.txt`).
Timing-dependent under load: Sunshine `connecting_never_waits_for_enets_first_retransmission`, RustDesk `the_connector_tells_the_round_trip_to_a_rustdesk_host`.
Server 209, updater 20, approval-channel 12, common 5: all pass. Web logic: 160, 158 pass, 2 todo.
