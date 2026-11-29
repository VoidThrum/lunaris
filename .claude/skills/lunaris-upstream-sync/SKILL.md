---
name: lunaris-upstream-sync
description: Use when fetching or cherry-picking from the original Lunaris (collyn/lunaris, remote upstream) in Lunaris Mini.
---

# Taking changes from upstream

NEVER merge upstream (user decision, 2026-11-29). Single fixes only: `git fetch upstream`, `git log --oneline main..upstream/main -- agent/src/bridge.rs agent/src/media_hub.rs agent/src/win_service.rs`, then `git cherry-pick -x <commit>` or port it by hand with credit in the message. Servers, clients, connectors and direct access are gone here: a fix there does not apply.

Nothing is sent upstream. Push only when the user asks. Never `git push --force`.
