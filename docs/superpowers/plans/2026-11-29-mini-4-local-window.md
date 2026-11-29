# Mini 4: the window at the computer - Implementation Plan

> **For agentic workers:** execute inline with superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** the person at the computer adds and removes devices, sees who controls it and cuts them off, on Linux and Windows.

**Architecture:** the helper's checked channel (approval-channel: Unix socket, Windows named pipe) carries the control requests of `web/control.rs` as well. The helper's window (QML) polls the status once a second. Chat and the server's page leave the helper.

**Spec:** `docs/superpowers/specs/2026-11-29-lunaris-mini-design.md`, "Hình dáng", "Trong phiên".

## Global Constraints

- The fingerprint is compared before a code is given out, in the agent (window and command line alike).
- A second device asks the person here; with nobody to ask it is told "busy".
- Disconnect ends the device's sign-in too.
- Never the microphone in place of the computer's sound.

### Tasks

- [ ] 1 channel: control request and reply lines. [ ] 2 agent: status, pair with fingerprint, disconnect, takeover asked. [ ] 3 window and tray. [ ] 4 real run on Xvfb, screenshot. [ ] 5 microphone fallback closed.
