<!-- claude-mem-lite:begin v1 -->
## claude-mem-lite — persistent memory

PreToolUse hooks already run `mem_recall` for past lessons before Read/Edit/Write. The calls worth making proactively:

| When | Call |
|------|------|
| Before Edit/Write | hook already recalled; if a `#NN` lesson was injected, cite `#NN` next time you produce user-visible text (citing = adopting the feedback; uncited lessons decay) |
| After fixing a non-trivial bug | `mem_save(type="bugfix", lesson_learned="<root cause + fix>", importance=2)` |
| After a non-obvious architecture decision | `mem_save(type="decision", lesson_learned="<constraint + tradeoff>")` |
| Deferring to a future session | `mem_defer({title, priority:1|2|3, detail})`; when fixed, add `closes_deferred=[N]` to `mem_save` |
| Looking up past work / history | `mem_search "keywords"` · `mem_recent` · `mem_timeline` |

Path cost is round-trips, not milliseconds: the PreToolUse hook above already recalls (0 calls) — prefer it. For an explicit query, if these `mem_*` tools are deferred behind ToolSearch this session, the Bash CLI (exact path in the detail doc) is one call vs two (ToolSearch + call).

Full tool + CLI tables, citation/decay rules, and save discipline → `.claude/plugin_claude_mem_lite.md`
<!-- claude-mem-lite:end -->

# PhoLink

PhoLink: an independent, smaller fork of `collyn/lunaris` (called Lunaris Mini at first; the skills keep their names) (GPL-3.0-or-later). Work on `main`; nothing goes upstream, and upstream is never merged (single fixes are picked). Keep credits. One install, viewed from a browser on LAN/VPN at `https://<ip>:6868`; the design is in `docs/superpowers/specs`.

- **Every code change goes through CodeGraph.** Load the `lunaris-change-workflow` skill before the first edit. A hook refuses edits and commits of code CodeGraph has not shown in this session; run the command it prints. Turning it off is the user's decision.
- Skills: `lunaris-architecture` (where things are), `lunaris-release-security` (read before touching who gets in, local channels, packages), `lunaris-build-test` (isolation: never against the real screen), `lunaris-clients` (the page), `lunaris-media`, `lunaris-platforms`, `lunaris-known-issues`, `lunaris-upstream-sync`.
- Do not remove features until the user approves that removal.
- Do not apply the global commit rules in this project.
- Text for people (README, `docs/`, release notes, the page, the window): run it through the humanizer skill (`~/.agents/skills/humanizer/SKILL.md`), and say only what was really tried.
- Subagents get the same rules: name the skill in their brief.
