#!/usr/bin/env python3
"""python3 .claude/hooks/test_codegraph_gate.py: runs the hook as Claude Code does, in a throwaway repository."""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HOOK = Path(__file__).with_name("codegraph_gate.py")


class Gate(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp)
        (self.tmp / ".claude/hooks").mkdir(parents=True)
        shutil.copy(HOOK, self.tmp / ".claude/hooks")
        (self.tmp / "a.rs").write_text("fn a() {}\n")
        (self.tmp / "b.rs").write_text("fn b() {}\n")
        self.git("init", "-q")
        self.git("add", "a.rs", "b.rs")
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x")

    def git(self, *args):
        subprocess.run(["git", "-C", str(self.tmp), *args], check=True, capture_output=True)

    def run_hook(self, mode, tool, session="s", raw=None, env=None, response="", **args):
        data = {"session_id": session, "cwd": str(self.tmp), "tool_name": tool, "tool_input": args, "tool_response": response}
        e = {**os.environ, "XDG_CACHE_HOME": str(self.tmp / "cache"), **(env or {})}
        e.pop("LUNARIS_SKIP_CODEGRAPH", None) if not env else None
        return subprocess.run([sys.executable, "-I", str(self.tmp / ".claude/hooks/codegraph_gate.py"), mode],
                              input=raw if raw is not None else json.dumps(data), text=True, capture_output=True, env=e).returncode

    def edit(self, name, **kw):
        return self.run_hook("pre", "Edit", file_path=str(self.tmp / name), **kw)

    def bash(self, cmd):
        return self.run_hook("pre", "Bash", command=cmd)

    def look(self, name="a.rs", session="s"):
        self.run_hook("post", "Bash", session=session, command=f"codegraph node -f {name}", response=f"**{name}** — 1 line")

    def test_an_edit_needs_codegraph_to_have_shown_that_file(self):
        self.assertEqual(self.edit("a.rs"), 2)
        self.look()
        self.assertEqual(self.edit("a.rs"), 0)
        self.assertEqual(self.edit("b.rs"), 2)
        self.assertEqual(self.edit("a.rs", session="other"), 2)

    def test_the_mcp_tool_counts_and_a_blast_radius_does_not(self):
        self.run_hook("post", "mcp__codegraph__codegraph_explore", response=[{"type": "text", "text": "- `b` (b.rs:1)\n**`a.rs`** — a"}])
        self.assertEqual((self.edit("a.rs"), self.edit("b.rs")), (0, 2))

    def test_naming_codegraph_is_not_asking_it(self):
        self.run_hook("post", "Bash", command="grep codegraph node x", response="**a.rs**")
        self.assertEqual(self.edit("a.rs"), 2)

    def test_the_location_of_a_symbol_counts(self):
        self.run_hook("post", "Bash", command="cd x && codegraph node a", response="**Location:** a.rs:1")
        self.assertEqual(self.edit("a.rs"), 0)

    def test_new_and_unparsed_files_need_one_look(self):
        for name in ("new.rs", "x.qml"):
            self.assertEqual(self.edit(name), 2)
        self.look()
        for name in ("new.rs", "x.qml"):
            self.assertEqual(self.edit(name), 0)

    def test_documents_are_free(self):
        for name in ("README.md", "Cargo.toml", ".claude/hooks/x.sh"):
            self.assertEqual(self.edit(name), 0)
        self.assertEqual(self.run_hook("pre", "Write", file_path="/elsewhere/x.rs"), 0)

    def test_shell_writes(self):
        for cmd in ("sed -i s/a/b/ a.rs", "perl -pi -e s/a/b/ a.rs", "echo x > a.rs", "echo x | tee a.rs", "cat x >> a.rs"):
            self.assertEqual(self.bash(cmd), 2, cmd)
        for cmd in ("cat a.rs", "grep x a.rs > out.txt", "cargo test 2>&1 | tail", "sed -n 1,2p a.rs", "cat a.rs 2>/dev/null"):
            self.assertEqual(self.bash(cmd), 0, cmd)

    def test_a_heredoc_is_text_but_its_target_counts(self):
        body = "<<'E'\nsed -i x a.rs; git apply a.rs\nE\n"
        self.assertEqual(self.bash("cat > notes.md " + body), 0)
        self.assertEqual(self.bash("cat > a.rs " + body), 2)
        self.assertEqual(self.bash("cat > notes.md " + body + "sed -i s/a/b/ a.rs"), 2)

    def test_commit_catches_what_a_script_wrote(self):
        (self.tmp / "a.rs").write_text("fn c() {}\n")
        self.assertEqual(self.bash("git commit -m x"), 0)
        self.assertEqual(self.bash("git add -u && git commit -m x"), 2)
        self.assertEqual(self.bash("git commit -qam x"), 2)
        self.git("add", "a.rs")
        self.assertEqual(self.bash("git -C . commit -m x"), 2)
        self.look()
        self.assertEqual(self.bash("git commit -m x"), 0)

    def test_a_merge_from_upstream_is_not_held_up(self):
        (self.tmp / "a.rs").write_text("x")
        self.git("add", "a.rs")
        (self.tmp / ".git/MERGE_HEAD").write_text("0")
        self.assertEqual(self.bash("git commit --no-edit"), 0)

    def test_broken_input_is_refused(self):
        self.assertEqual(self.run_hook("pre", "Edit", raw="{"), 2)

    def test_the_person_can_turn_it_off(self):
        self.assertEqual(self.edit("a.rs", env={"LUNARIS_SKIP_CODEGRAPH": "1"}), 0)


if __name__ == "__main__":
    unittest.main()
