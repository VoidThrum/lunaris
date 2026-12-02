#!/usr/bin/env python3
"""Claude Code hook: text for people is written with the humanizer skill at hand.

pre   PreToolUse Edit|Write|NotebookEdit|Bash: refuses (exit 2) a change or a
      commit of text for people (README, SECURITY, docs/, the page's texts,
      the window) while the humanizer skill was not loaded in this session.
post  PostToolUse Skill|Read: remembers that it was loaded.
      PostToolUse Edit|Write: after such a change, asks for the check.

It guards habits, it is no sandbox. Set LUNARIS_SKIP_TEXT_GATE=1 in the
environment Claude Code is started from to turn it off (a person's decision).
"""
import hashlib
import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SKILL_FILE = Path.home() / ".agents/skills/humanizer/SKILL.md"
COMMIT = re.compile(r"\bgit\b[^;&|\n]*\scommit\b")
STAGES = re.compile(r"\bgit\b[^;&|\n]*\sadd\b|\scommit\b[^;&|\n]*\s(?:-[a-zA-Z]*a|--all)")
WRITES = re.compile(r"\b(?:sed|perl)\b[^;|\n]*\s-[a-zA-Z]*i|\bgit\s+apply\b|\bpatch\b|\btee\b|>\s*[^&\s]")

CHECK = ("Text for people changed ({names}). Check what you wrote against the humanizer skill's "
         "patterns, and say only what was really tried; nothing that was not run or seen.")


def for_people(name):
    """README, SECURITY, docs/, media/PHOLINK.md, the page's texts, the window."""
    if not name:
        return False
    p = Path(name)
    if name in ("README.md", "SECURITY.md", "media/PHOLINK.md"):
        return True
    if name.startswith("docs/") and p.suffix == ".md":
        return True
    if name.startswith("agent/src/web/page/") and (p.name == "text.js" or p.suffix == ".html"):
        return True
    return name.startswith("approval-helper/qml/") and p.suffix == ".qml"


def state_file(data):
    key = hashlib.sha256(f"{ROOT}|{data.get('session_id', '')}".encode()).hexdigest()[:20]
    base = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "lunaris-text-gate"
    base.mkdir(parents=True, exist_ok=True)
    return base / key


def rel(path, cwd):
    p = Path(path)
    p = (p if p.is_absolute() else Path(cwd or ROOT) / p).resolve()
    try:
        return p.relative_to(ROOT).as_posix()
    except ValueError:
        return None


def git(*args):
    out = subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, text=True, check=True).stdout
    return [n for n in out.split("\0") if n]


def pre(data):
    tool, args, cwd = data.get("tool_name"), data.get("tool_input") or {}, data.get("cwd")
    if tool != "Bash":
        names = [rel(args.get("file_path") or args.get("notebook_path") or "", cwd)]
    else:
        cmd = re.sub(r"(<<-?\s*[\"']?(\w+)[\"']?[^\n]*\n).*?^\s*\2[ \t]*$", r"\1", args.get("command", ""), flags=re.S | re.M)
        names = []
        if WRITES.search(cmd):
            # `>` and tee: only their target. sed -i, git apply, ...: every file named.
            targets = re.findall(r"(?:>>?|\btee\s+(?:-a\s+)?)\s*[\"']?([\w./+-]+)", cmd)
            edits = re.search(r"\b(?:sed|perl)\b[^;|\n]*\s-[a-zA-Z]*i|\bgit\s+apply\b|\bpatch\b", cmd)
            names += [rel(w, cwd) for w in (re.findall(r"[\w./+-]+\.\w+", cmd) if edits else targets)]
        if COMMIT.search(cmd) and not (ROOT / ".git/MERGE_HEAD").exists():
            names += git("diff", "--cached", "--name-only", "--diff-filter=AM", "-z")
            if STAGES.search(cmd):
                names += git("diff", "--name-only", "--diff-filter=AM", "-z")
    names = sorted({n for n in names if for_people(n)})
    if names and not state_file(data).exists():
        print("Blocked - text for people: " + ", ".join(names), file=sys.stderr)
        print("Load the humanizer skill first (Skill `humanizer:humanizer`, or Read "
              f"{SKILL_FILE}), write by it, and say only what was really tried. Then retry.", file=sys.stderr)
        sys.exit(2)


def post(data):
    tool, args = data.get("tool_name", ""), data.get("tool_input") or {}
    if tool == "Skill" and "humanizer" in str(args.get("skill", "")):
        state_file(data).touch()
    elif tool == "Read" and Path(args.get("file_path", "")).resolve() == SKILL_FILE.resolve():
        state_file(data).touch()
    elif tool in ("Edit", "Write", "NotebookEdit"):
        name = rel(args.get("file_path") or args.get("notebook_path") or "", data.get("cwd"))
        if for_people(name):
            print(json.dumps({"hookSpecificOutput": {"hookEventName": "PostToolUse",
                                                     "additionalContext": CHECK.format(names=name)}}))


def main():
    if os.environ.get("LUNARIS_SKIP_TEXT_GATE") == "1":
        return
    mode = sys.argv[1]
    try:
        data = json.load(sys.stdin)
        pre(data) if mode == "pre" else post(data)
    except Exception as e:  # a broken gate must not be an open one
        print(f"text_gate {mode}: {type(e).__name__}: {e}", file=sys.stderr)
        sys.exit(2 if mode == "pre" else 1)


if __name__ == "__main__":
    main()
