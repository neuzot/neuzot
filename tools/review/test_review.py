"""Run the real CLI in disposable repositories, without touching local reviews."""

from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

import review


class ReviewTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.git("init", "-q")
        (self.root / ".gitignore").write_text(".review/\nignored/\n")
        self.config = self.root / "tools/review/scopes.toml"
        self.config.parent.mkdir(parents=True)
        self.script = self.config.with_name("review.py")
        shutil.copyfile(review.__file__, self.script)
        self.config.write_text("""
[owners."."]
project = [".gitignore", "tools"]
memo = ["app/memo"]
[cross]
flow = ["app/memo.rs"]
""")
        self.module = self.root / "app/memo.rs"
        self.module.parent.mkdir()
        self.module.write_text("mod memo;\n")
        self.git("add", ".")
        self.checklist = self.root / ".review/memo.md"

    def git(self, *args, cwd=None):
        return subprocess.check_output(["git", *args], cwd=cwd or self.root, text=True).strip()

    def cli(self, *args, code=0):
        result = subprocess.run([sys.executable, "-B", self.script, *args],
                                cwd=self.root, text=True, capture_output=True)
        output = result.stdout + result.stderr
        self.assertEqual(result.returncode, code, output)
        return output

    def check_all(self, scope):
        path = self.root / ".review" / (scope + ".md")
        path.write_text(path.read_text().replace("[ ]", "[x]"))

    def test_new_descendants_and_ignored_files(self):
        (self.root / "ignored").mkdir()
        (self.root / "ignored/cache").touch()
        (self.root / "app/memo").mkdir()
        (self.root / "app/memo/new file.py").touch()
        self.assertIn("app/memo/new file.py", self.cli("show", "memo"))
        (self.root / "app/memory.rs").touch()
        self.assertIn("unassigned: app/memory.rs", self.cli("check", code=2))

    def test_primary_overlap_and_empty_paths(self):
        self.config.write_text('[owners."."]\na = ["app"]\nb = ["app/memo", "typo"]')
        errors = self.cli("check", code=2)
        self.assertIn("duplicate: app/memo.rs", errors)
        self.assertIn("empty rule: b -> typo", errors)

    def test_unknown_scope_fails_before_writing(self):
        self.assertIn("unknown scope", self.cli("prepare", "missing", code=2))
        self.assertFalse(self.checklist.parent.exists())

    def test_independent_cross_review_and_changed_content(self):
        self.cli("check")
        self.cli("verify", code=1)
        for scope in ("project", "memo"):
            self.cli("prepare", scope)
            self.cli("verify", scope, code=1)
            self.check_all(scope)
            self.cli("verify", scope)
        self.cli("verify", code=1)
        self.cli("prepare", "flow")
        self.check_all("flow")
        self.cli("verify")
        self.module.write_text("changed")
        self.assertIn("changed", self.cli("verify", "memo", code=1))
        self.cli("verify", "flow", code=1)
        self.cli("prepare", "memo")
        self.assertNotIn("[x]", self.checklist.read_text())

    def test_refresh_preserves_only_unchanged_checks(self):
        self.cli("prepare", "memo")
        self.check_all("memo")
        (self.root / "app/memo").mkdir()
        extra = self.root / "app/memo/extra.rs"
        extra.touch()
        self.cli("verify", "memo", code=1)
        self.cli("prepare", "memo")
        self.assertEqual(self.checklist.read_text().count("[x]"), 1)
        self.check_all("memo")
        self.cli("verify", "memo")
        extra.unlink()
        self.assertIn("removed", self.cli("verify", "memo", code=1))
        self.cli("prepare", "memo")
        self.cli("verify", "memo")
        self.module.unlink()
        self.assertIn("(deleted)", self.cli("verify", "memo", code=1))

    def test_malformed_or_duplicate_checklist_is_not_overwritten(self):
        self.cli("prepare", "memo")
        original = self.checklist.read_text()
        for bad in (original * 2, original + "note\n"):
            self.checklist.write_text(bad)
            self.cli("prepare", "memo", code=2)
            self.assertEqual(self.checklist.read_text(), bad)

    def test_nested_submodules_and_missing_checkout(self):
        repo = self.root
        for name in ("sub", "nested"):
            child = repo / name
            child.mkdir()
            self.git("init", "-q", cwd=child)
            (child / "src.rs").touch()
            self.git("add", "src.rs", cwd=child)
            self.git("-c", "user.name=Local", "-c", "user.email=local@example.invalid",
                     "-c", "commit.gpgSign=false", "commit", "-qm", "fixture", cwd=child)
            oid = self.git("rev-parse", "HEAD", cwd=child)
            self.git("update-index", "--add", "--cacheinfo", f"160000,{oid},{name}", cwd=repo)
            repo = child
        self.config.write_text(self.config.read_text().replace('".gitignore",', '"sub", ".gitignore",'))
        (repo / "pending.rs").touch()
        output = self.cli("show", "project")
        self.assertIn("sub/nested/src.rs", output)
        self.assertIn("sub/nested/pending.rs", output)
        repo.rename(self.root / "ignored-child")
        self.assertIn("submodule unavailable", self.cli("check", code=2))

    def test_executable_and_symlink_changes(self):
        before = review.snapshot(self.module)
        self.module.chmod(0o755)
        self.assertNotEqual(before, review.snapshot(self.module))
        self.module.unlink()
        self.module.symlink_to("one")
        link = review.snapshot(self.module)
        self.module.unlink()
        self.module.symlink_to("two")
        self.assertNotEqual(link, review.snapshot(self.module))


if __name__ == "__main__":
    unittest.main()
