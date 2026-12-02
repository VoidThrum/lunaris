# PhoLink

PhoLink is an independent, smaller fork of `collyn/lunaris` (called Lunaris Mini at first; project skills keep their `lunaris-*` names), licensed under `GPL-3.0-or-later` (workspace v0.9.8). Work on `main`; nothing goes upstream, and upstream is never merged (only single fixes are cherry-picked or ported). Keep credits, `LICENSE`, and notices. One install, viewed from a browser on LAN/VPN at `https://<ip>:6868` (or via the GitHub Pages client over WebTransport UDP 6868). Design specs live in `docs/superpowers/specs/`.

## Core workflow rules

- **Every code change starts with CodeGraph.** Load the `lunaris-change-workflow` skill before the first edit. Antigravity does not run Claude's `.claude/hooks/codegraph_gate.py` hook automatically, so enforce the workflow directly: explore symbols via the `codegraph_explore` MCP tool (or `codegraph` CLI), inspect blast radius before editing, and sync/index CodeGraph after changes (`codegraph sync -q . && codegraph affected <changed files>`, plus `codegraph index` when finishing).
- **Do not remove features** until the user explicitly approves that removal.
- **Do not apply global commit rules** in this project.
- **Human-facing text** (`README.md`, `docs/`, release notes, the browser page in `agent/src/web/page/`, and the approval window in `approval-helper/`): run it through the `humanizer` skill (`~/.gemini/config/skills/humanizer/SKILL.md`), and state only what was actually tested and verified.
- **Subagents inherit these rules**: explicitly name the relevant `lunaris-*` skill(s) in every subagent's prompt/brief.

## Project skills (`.agents/skills/`)

Load the relevant skill before working in its area:

- `lunaris-change-workflow` — **Load before any code edit.** CodeGraph-first workflow, blast radius checks, and verification steps.
- `lunaris-architecture` — Where modules live across `agent`, `agent/src/web`, `agent/src/web/page`, `common`, `approval-channel`, `approval-helper`, `updater`, and cross-file constraints.
- `lunaris-release-security` — **Read before touching** `agent/src/web/`, `approval*`, `tls.rs`, control commands, updater, signing keys, firewall rules, packages, or releases.
- `lunaris-build-test` — Environment variables, build/test commands, isolation rules (never test against the real screen or `/dev/uinput`), and missing libraries.
- `lunaris-clients` — Browser page ES modules (`agent/src/web/page/`), WebRTC data channels, binary input packets, phone/touch UI, and README screenshot regeneration.
- `lunaris-media` — Screen capture, encoders (`media/` / `lunaris-media`), frame pacing, audio, cursor, input injection, and symptom triage.
- `lunaris-platforms` — Linux desktop/system/capture systemd units, Windows service, config files, `.deb`, NSIS installer, and release workflow.
- `lunaris-known-issues` — Known and suspected bugs across Linux, Windows, media, and browser clients.
- `lunaris-upstream-sync` — Rules for picking single fixes from `collyn/lunaris` and respecting the GPL vs. AGPL boundary.

## Persistent memory (`claude-mem-lite` MCP)

`claude-mem-lite` is available as an MCP server (`mem_recall`, `mem_search`, `mem_recent`, `mem_timeline`, `mem_save`, `mem_defer`, `mem_defer_list`, `mem_defer_drop`). Because Antigravity does not run Claude's `PreToolUse` auto-recall hook, call `mem_recall` or `mem_search` proactively when investigating recurring areas or non-obvious behavior, and record durable lessons:

- After fixing a non-trivial bug: `mem_save(type="bugfix", lesson_learned="<root cause + fix>", importance=2)`
- After a non-obvious architecture decision: `mem_save(type="decision", lesson_learned="<constraint + tradeoff>")`
- When deferring work to a future session: `mem_defer({title, priority: 1|2|3, detail})`; when resolved, pass `closes_deferred=[N]` to `mem_save`.
- If a `#NN` lesson is recalled and applied, cite `#NN` in your response.
