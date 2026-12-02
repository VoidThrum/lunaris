#!/usr/bin/env python3
"""python3 .claude/hooks/test_text_gate.py: runs the hook as Claude Code does, in a throwaway repository."""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HOOK = Path(__file__).with_name("text_gate.py")


class Gate(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp)
        (self.tmp / ".claude/hooks").mkdir(parents=True)
        shutil.copy(HOOK, self.tmp / ".claude/hooks")
        for name in ["README.md", "docs/releases/v1.md", "agent/src/web/page/text.js", "agent/src/web/page/viewer.js",
                     "approval-helper/qml/Main.qml", "a.rs", "docs/images/make/run.sh"]:
            (self.tmp / name).parent.mkdir(parents=True, exist_ok=True)
            (self.tmp / name).write_text("x\n")
        self.git("init", "-q")
        self.git("add", ".")
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x")

    def git(self, *args):
        subprocess.run(["git", "-C", str(self.tmp), *args], check=True, capture_output=True)

    def run_hook(self, mode, tool, session="s", raw=None, env=None, **args):
        data = {"session_id": session, "cwd": str(self.tmp), "tool_name": tool, "tool_input": args}
        e = {**os.environ, "XDG_CACHE_HOME": str(self.tmp / "cache"), **(env or {})}
        e.pop("LUNARIS_SKIP_TEXT_GATE", None) if not env else None
        return subprocess.run([sys.executable, "-I", str(self.tmp / ".claude/hooks/text_gate.py"), mode],
                              input=raw if raw is not None else json.dumps(data), text=True, capture_output=True, env=e)

    def edit(self, name, **kw):
        return self.run_hook("pre", "Edit", file_path=str(self.tmp / name), **kw).returncode

    def bash(self, cmd, **kw):
        return self.run_hook("pre", "Bash", command=cmd, **kw).returncode

    def load(self, session="s"):
        self.run_hook("post", "Skill", session=session, skill="humanizer:humanizer")

    def test_text_for_people_waits_for_the_skill(self):
        for name in ["README.md", "docs/releases/v1.md", "agent/src/web/page/text.js", "approval-helper/qml/Main.qml"]:
            self.assertEqual(self.edit(name), 2, name)
        self.load()
        for name in ["README.md", "docs/releases/v1.md", "agent/src/web/page/text.js", "approval-helper/qml/Main.qml"]:
            self.assertEqual(self.edit(name), 0, name)

    def test_code_is_not_its_business(self):
        for name in ["a.rs", "agent/src/web/page/viewer.js", "docs/images/make/run.sh", "CLAUDE.md"]:
            self.assertEqual(self.edit(name), 0, name)

    def test_per_session(self):
        self.load("other")
        self.assertEqual(self.edit("README.md"), 2)

    def test_reading_the_skill_file_counts(self):
        skill = Path.home() / ".agents/skills/humanizer/SKILL.md"
        self.run_hook("post", "Read", file_path=str(skill))
        self.assertEqual(self.edit("README.md"), 0)

    def test_another_skill_does_not(self):
        self.run_hook("post", "Skill", skill="lunaris-build-test")
        self.assertEqual(self.edit("README.md"), 2)

    def test_shell_writes(self):
        self.assertEqual(self.bash("sed -i s/a/b/ README.md"), 2)
        self.assertEqual(self.bash("echo x > docs/releases/v1.md"), 2)
        self.assertEqual(self.bash("grep x README.md > /tmp/out.txt"), 0)
        self.assertEqual(self.bash("cat README.md"), 0)

    def test_commit(self):
        (self.tmp / "README.md").write_text("y\n")
        self.assertEqual(self.bash("git commit -am x"), 2)
        self.git("add", "README.md")
        self.assertEqual(self.bash("git commit -m x"), 2)
        self.load()
        self.assertEqual(self.bash("git commit -m x"), 0)

    def test_a_commit_of_code_only(self):
        (self.tmp / "a.rs").write_text("y\n")
        self.git("add", "a.rs")
        self.assertEqual(self.bash("git commit -m x"), 0)

    def test_after_a_change_it_asks_for_the_check(self):
        out = self.run_hook("post", "Edit", file_path=str(self.tmp / "README.md")).stdout
        self.assertIn("humanizer", json.loads(out)["hookSpecificOutput"]["additionalContext"])
        self.assertEqual(self.run_hook("post", "Edit", file_path=str(self.tmp / "a.rs")).stdout, "")

    def test_broken_input_is_refused(self):
        self.assertEqual(self.run_hook("pre", "Edit", raw="{").returncode, 2)

    def test_turned_off(self):
        self.assertEqual(self.run_hook("pre", "Edit", env={"LUNARIS_SKIP_TEXT_GATE": "1"}, file_path=str(self.tmp / "README.md")).returncode, 0)


if __name__ == "__main__":
    unittest.main()
