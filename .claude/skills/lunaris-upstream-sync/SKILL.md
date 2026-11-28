---
name: lunaris-upstream-sync
description: Use when fetching, merging or cherry-picking from the original Lunaris (collyn/lunaris, remote upstream), or resolving conflicts after it, in Lunaris Mini.
---

# Taking changes from upstream

Work is on `main`. `upstream` is the original (its push address is disabled); `origin` is the fork. Nothing is sent upstream.

1. Clean tree. `git fetch upstream`, then `git log --oneline main..upstream/main`.
2. One fix: `git cherry-pick -x <commit>`. Everything: `git merge --no-commit --no-ff upstream/main`.
3. Conflicts: `codegraph explore` the symbols of both sides. Keep Mini's side of the list below.
4. `codegraph sync -q .`, tests of lunaris-build-test, the check below, then commit if the user asked (the hook lets merge commits through: the review is yours).
5. Push only when the user asked.

## Mini's side always wins

- `updater/src/lib.rs`, `server/src/update_notice.rs`, `server_info.rs`, `web/src/serverInfo.ts`: addresses.
- `updater/src/verify.rs`: key. `server/src/install/agent.sh`, `agent.ps1`: address and fail-closed checks.
- `.github/workflows/release.yml`: started by hand only.
- README head, `.claude/`, `.mcp.json`, `CLAUDE.md`, `.gitignore`.

A merge without a conflict can undo these too. Before committing it: `git diff HEAD -- updater server/src/install .github`, and `git grep -n "collyn/lunaris/releases" -- '*.rs' '*.ts' '*.sh' '*.ps1'` finds nothing.

Never: `git push --force`, GitHub's "Discard commits", `git reset --hard` without the user's word.
