# Terminal in PhoLink (Linux first)

Approved by the user on 2026-11-30: a general shell of this computer, as text, in the browser. PhoLink knows nothing of what runs in it: no Claude or Gemini button, no reading of their files or tokens, nothing typed by itself.

## Rules

1. Off for every device. `ask` or `always` is set per device, at this computer, and raised only while nobody is in control.
2. `ask`: the person here accepts each new shell. While that question is shown, the remote mouse and keyboard do nothing (releases still pass), and the question takes no keyboard answer. `always`: also while nobody is here.
3. One shell at a time. Only the connection in control opens it, types into it and sees it.
4. Banner, tray and the 15-minute notice say that a terminal is open. The window here shows its screen and can close it.
5. Disconnect, revoking, `off`, the session's end, another device taking over, the page leaving on purpose: the shell and what it started are killed at once. A lost connection: after 2 minutes. What it started is found by its session id and by `PHOLINK_TERMINAL=<tag>` in its environment (a program that clears both, or is started by a service such as docker, escapes: say so in SECURITY.md).
6. Never as root. Not on Windows yet. Contents are in memory only, never in a file or log.
7. Nothing a browser or a program in the shell sends may panic (release builds abort).

## Approaches

Over the signaling connection (chosen): it already ends with the session and works for both ways in. A WebRTC data channel: faster under loss, but another end to guard. A port of its own (ttyd): another way in. The PTY with libc: no new dependency; `alacritty_terminal` only to render the screen for the window.

## Wire: `{"type":"Terminal","payload":{...}}`

Payload: `target_id` ("this" on the page), `action`, and where used `data` (base64), `status`, `n`, `cols`, `rows`. Absent fields are ""/0. At most 8 KiB (raw) of input in one message, 50 messages a second; output at most 16 KiB (raw).

Browser to agent:
- `open` {cols, rows}: a new shell, or the one this device left less than 2 minutes ago
- `input` {data}
- `resize` {cols, rows} (clamped to 20..400 x 5..200)
- `ack` {n}: bytes of output drawn since `opened` (all together). The agent stops at 256 KiB not acknowledged
- `close`: kill it

Agent to browser:
- `waiting`: the person here is being asked
- `opened` {status: "new" | "resumed"}: counting begins at 0
- `output` {data, n, status}: n = all bytes since `opened`, this included. status "replay": what was shown before; what xterm answers to it is not typed
- `refused` {status: "off" | "denied" | "timeout" | "unattended" | "busy" | "unavailable"}
- `ended` {status: "exit" | "closed"}

`about.terminal` is "off" | "ask" | "always" when signed in (absent: an older or other PhoLink, no button; "off": the button says where to allow it).

## The window (control.rs)

- `Status`: `terminal_supported` (bool), `terminal`: null or `{name, address, attached, minutes}`; each device has `terminal`: "off" | "ask" | "always"; each notice has `terminal` (bool)
- `{"cmd":"terminal_allow","id":...,"mode":"off|ask|always"}` -> `{"ok":true}` or `{"error":...}` (refused, when raised, while somebody is in control)
- `{"cmd":"terminal_screen"}` -> `{"open":bool,"text":"lines"}` (plain text)
- `{"cmd":"terminal_close"}` -> `{"ok":true}`
- approval question of kind "terminal"

## Parts

- `agent/src/web/shell.rs`: PTY, buffer, screen, killing (Linux; stubs elsewhere)
- `agent/src/web/terminal.rs` and `common`, `access`, `listener`, `control`, `remind`, `approval`, `bridge`: who may, and when it ends
- `agent/src/web/page/terminal.js`, `xterm*`: the page
- `approval-helper`: the window
