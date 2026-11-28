#!/usr/bin/env python3
"""Claude Code hook: code is changed only after CodeGraph was asked about it.

pre   PreToolUse Edit|Write|NotebookEdit|Bash: refuses a change (exit 2) of a
      file CodeGraph has not shown in this session.
post  PostToolUse Bash|codegraph_explore|Edit|Write: remembers the files
      CodeGraph showed, and syncs the index after a change.

It guards habits, it is no sandbox: a script that writes files is caught at
`git commit` at the latest. Set LUNARIS_SKIP_CODEGRAPH=1 in the environment
Claude Code is started from to turn it off (a person's decision).
"""
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
# Languages CodeGraph indexes here: the file itself must have been shown.
INDEXED = {".rs", ".ts", ".tsx", ".js", ".c", ".cpp", ".h"}
# Code it cannot parse: one CodeGraph look at what uses it is enough.
OTHER = {".qml", ".sh", ".ps1", ".nsi", ".css", ".html", ".proto"}
# Not the project's own code.
EXEMPT = (".claude/", ".codegraph/", "target/", "web/node_modules/", "web/dist/")
CALL = re.compile(r"(?:^|[;&|(\n])\s*(?:timeout\s+\d+\s+)?codegraph\s+(?:explore|node)\b")
WRITES = re.compile(r"\b(?:sed|perl)\b[^;|\n]*\s-[a-zA-Z]*i|\bgit\s+apply\b|\bpatch\b|\btee\b|>\s*[^&\s]")
COMMIT = re.compile(r"\bgit\b[^;&|\n]*\scommit\b")
STAGES = re.compile(r"\bgit\b[^;&|\n]*\sadd\b|\scommit\b[^;&|\n]*\s(?:-[a-zA-Z]*a|--all)")


def state_file(data):
    key = hashlib.sha256(f"{ROOT}|{data.get('session_id', '')}".encode()).hexdigest()[:20]
    base = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "lunaris-codegraph"
    base.mkdir(parents=True, exist_ok=True)
    return base / key


def seen(data):
    f = state_file(data)
    return set(f.read_text().split("\n")) - {""} if f.exists() else set()


def remember(data, files):
    with state_file(data).open("a") as f:  # appended: parallel hooks lose nothing
        f.writelines(name + "\n" for name in files)


def rel(path, cwd):
    p = Path(path)
    p = (p if p.is_absolute() else Path(cwd or ROOT) / p).resolve()
    try:
        return p.relative_to(ROOT).as_posix()
    except ValueError:
        return None


def problem(name, known):
    if name is None or name.startswith(EXEMPT):
        return None
    ext = Path(name).suffix
    if ext in INDEXED and (ROOT / name).exists() and name not in known:
        return f"codegraph node -f {name}   (or: codegraph explore \"<symbols in it>\")"
    if ext in INDEXED | OTHER and not known:
        return f"codegraph explore \"<symbols around {name}>\""
    return None


def git(*args):
    out = subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, text=True, check=True).stdout
    return [n for n in out.split("\0") if n]


def refuse(problems):
    print("Blocked - ask CodeGraph about this code before changing it. Run:", file=sys.stderr)
    for p in sorted(set(problems)):
        print("  " + p, file=sys.stderr)
    print("Read callers and blast radius, then retry. Skill: lunaris-change-workflow.", file=sys.stderr)
    sys.exit(2)


def pre(data):
    tool, args, cwd = data.get("tool_name"), data.get("tool_input") or {}, data.get("cwd")
    known = seen(data)
    if tool != "Bash":
        names = [rel(args.get("file_path") or args.get("notebook_path") or "", cwd)]
    else:
        # What a heredoc holds is text, not commands (its target is on the first line).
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
    problems = [p for p in (problem(n, known) for n in names) if p]
    if problems:
        if not shutil.which("codegraph"):
            problems.append("codegraph is not installed: ask the user to install it, then `codegraph init`")
        refuse(problems)


def post(data):
    tool, args = data.get("tool_name", ""), data.get("tool_input") or {}
    if tool in ("Edit", "Write", "NotebookEdit"):
        name = rel(args.get("file_path") or args.get("notebook_path") or "", data.get("cwd"))
        if name and Path(name).suffix in INDEXED:
            # Let through by `pre`: a new file is known to its author.
            remember(data, [name])
            if shutil.which("codegraph"):
                subprocess.Popen(["codegraph", "sync", "-q", str(ROOT)], stdin=subprocess.DEVNULL,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        return
    if tool == "Bash" and not CALL.search(args.get("command", "")):
        return
    text = json.dumps(data.get("tool_response"), ensure_ascii=False)
    # Files whose source was shown: `**path**` / **`path`** headings, and the
    # location line of `codegraph node <symbol>`. Not the blast radius list.
    shown = re.findall(r"\*\*`?([\w./+-]+\.\w+)`?\*\*", text)
    shown += re.findall(r"\*\*Location:\*\*\s*`?([\w./+-]+\.\w+)", text)
    remember(data, [n for n in shown if (ROOT / n).is_file()])


def main():
    if os.environ.get("LUNARIS_SKIP_CODEGRAPH") == "1":
        return
    mode = sys.argv[1]
    try:
        data = json.load(sys.stdin)
        pre(data) if mode == "pre" else post(data)
    except Exception as e:  # a broken gate must not be an open one
        print(f"codegraph_gate {mode}: {type(e).__name__}: {e}", file=sys.stderr)
        sys.exit(2 if mode == "pre" else 1)


if __name__ == "__main__":
    main()
