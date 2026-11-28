---
name: lunaris-change-workflow
description: Use when editing, adding, removing, renaming or refactoring any code in this repository, or when an edit or commit is refused with the message "Blocked - ask CodeGraph about this code".
---

# Changing code in Lunaris Mini

Every code change starts from CodeGraph: it shows callers, callees and routes that grep misses. A hook (`.claude/hooks/codegraph_gate.py`) refuses edits and commits of files it has not shown in this session.

## Steps

1. **Locate**: load the skill for the area (table below). It names the symbols to ask for.
2. **Ask**: `codegraph explore "SymbolA SymbolB"` with symbol names, not a sentence. Then `codegraph node -f <path>` for each file to change (`--offset`/`--limit` for long ones).
3. **Blast radius**: `codegraph impact <symbol>` and `codegraph callers <symbol>`. List what must change together before the first edit.
4. **Test first** where behaviour changes; then the smallest edit.
5. **After**: `codegraph sync -q . && codegraph affected <changed files>`, then run those tests and the ones in lunaris-build-test.
6. **Report** what ran, and what could not be built here.

| Area | Skill |
|---|---|
| Where is it, how do parts connect | lunaris-architecture |
| Settings, messages, mouse/keyboard, routes, web text | lunaris-recipes |
| Commands, missing system libraries | lunaris-build-test |
| Updates, installers, signing, release workflow | lunaris-release-security |
| Capture, encoders, sound, injected input | lunaris-media |
| Server | lunaris-server |
| Web and native viewer, data channels | lunaris-clients |
| Services, config, file access, packaging | lunaris-platforms |
| Bugs already suspected | lunaris-known-issues |
| Taking changes from the original project | lunaris-upstream-sync |

## What CodeGraph does not see

- QML, shell, PowerShell, NSIS, CSS, proto, `Cargo.toml`: Read and grep them, after a CodeGraph look at the code that uses them.
- The `lunaris-media` crate (capture, encoders, `InputInjector`): its source is in cargo's checkout, see lunaris-media.
- String contracts: JSON keys, data channel labels, i18n keys, setting names. Also `git grep` the string.
- `cfg(target_os)` code: indexed, but this machine compiles only its own.

Same names exist on several paths: a search for mouse or input code finds `agent/src/rustdesk` and `agent/src/connector` first. Check the file path before editing.

## When refused

Run the command the message prints, read it, retry. Do not write the file through a script instead: the commit is checked too. Turning the hook off (`LUNARIS_SKIP_CODEGRAPH=1`) is the user's decision. If `codegraph` is missing, tell the user; do not work around it.
