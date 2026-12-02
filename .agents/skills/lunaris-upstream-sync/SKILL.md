---
name: lunaris-upstream-sync
description: >-
  Use when fetching, reviewing, or cherry-picking single fixes from the
  original Lunaris repository (collyn/lunaris, git remote upstream) into
  PhoLink.
---

# Taking changes from upstream

- **NEVER merge upstream** (user decision, 2026-11-29).
- Pick single fixes only:
  1. `git fetch upstream`
  2. `git log --oneline main..upstream/main -- agent/src/bridge.rs agent/src/media_hub.rs agent/src/win_service.rs`
  3. `git cherry-pick -x <commit>` or port manually with credit in the commit message.
- Servers, native clients, connectors, and upstream direct access were removed in PhoLink: fixes in those areas do not apply.
- **License boundary**: from `0.8.11` onward (and `lunaris-media` after `1dc3e66`), upstream switched to `AGPL-3.0-or-later`, whereas PhoLink is `GPL-3.0-or-later`. Picking anything from AGPL revisions requires explicit user approval each time.
- Nothing is sent upstream. Push only when the user asks. Never run `git push --force`.
