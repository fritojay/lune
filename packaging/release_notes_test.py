#!/usr/bin/env python3
"""Tests release-notes.py against a throwaway repository.

    python3 packaging/release_notes_test.py
"""

import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "release-notes.py"
# Ignore the machine's git config (signing, hooks) and give commits an author.
GIT_ENV = {
    **os.environ,
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_AUTHOR_NAME": "Test",
    "GIT_AUTHOR_EMAIL": "test@example.invalid",
    "GIT_COMMITTER_NAME": "Test",
    "GIT_COMMITTER_EMAIL": "test@example.invalid",
}


class ReleaseNotes(unittest.TestCase):
    def setUp(self) -> None:
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.repo = temp.name
        self.git("init", "-q")

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, env=GIT_ENV, check=True,
                              capture_output=True, text=True).stdout.strip()

    def commit(self, subject: str) -> str:
        self.git("commit", "-q", "--allow-empty", "-m", subject)
        return self.git("rev-parse", "--short", "HEAD")

    def notes(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run([SCRIPT, *args], cwd=self.repo, env=GIT_ENV, check=True,
                              capture_output=True, text=True)

    def test_lists_user_visible_commits_since_the_last_tag_by_type_oldest_first(self) -> None:
        self.commit("feat: before the release")
        self.git("tag", "-a", "v1.0.0", "-m", "first")
        fix = self.commit("fix(windows): a platform fix")
        feat = self.commit("feat!: a breaking feature")
        self.commit("refactor: not listed")
        perf = self.commit("perf: faster")
        later_fix = self.commit("fix: another fix")
        self.commit("1.1.0")
        notes = self.notes()
        self.assertEqual(notes.stdout, (
            "## Features\n\n"
            f"- {feat} feat!: a breaking feature\n\n"
            "## Fixes\n\n"
            f"- {fix} fix(windows): a platform fix\n"
            f"- {later_fix} fix: another fix\n\n"
            "## Performance\n\n"
            f"- {perf} perf: faster\n"
        ))
        self.assertIn("1.1.0", notes.stderr)

    def test_a_tag_gets_the_commits_since_the_tag_before_it(self) -> None:
        self.git("commit", "-q", "--allow-empty", "-m", "chore: start")
        self.git("tag", "v1.0.0")
        fix = self.commit("fix: in 1.1.0")
        self.git("tag", "-a", "v1.1.0", "-m", "second")
        self.commit("feat: after 1.1.0")
        self.assertEqual(self.notes("v1.1.0").stdout, f"## Fixes\n\n- {fix} fix: in 1.1.0\n")

    def test_without_a_tag_every_commit_counts(self) -> None:
        feat = self.commit("feat: first")
        self.assertEqual(self.notes().stdout, f"## Features\n\n- {feat} feat: first\n")

    def test_nothing_to_list_prints_nothing_and_says_so(self) -> None:
        self.commit("feat: released")
        self.git("tag", "v1.0.0")
        self.commit("docs: only docs")
        notes = self.notes()
        self.assertEqual(notes.stdout, "")
        self.assertIn("since v1.0.0", notes.stderr)

    def test_a_pre_release_gets_the_commits_since_the_pre_release_before_it(self) -> None:
        self.git("commit", "-q", "--allow-empty", "-m", "chore: start")
        self.git("tag", "v1.0.0")
        self.commit("feat: in rc.1")
        self.git("tag", "v2.0.0-rc.1")
        fix = self.commit("fix: in rc.2")
        self.git("tag", "v2.0.0-rc.2")
        self.assertEqual(self.notes("v2.0.0-rc.2").stdout, f"## Fixes\n\n- {fix} fix: in rc.2\n")

    def test_a_final_release_gets_every_commit_since_the_last_final_release(self) -> None:
        self.git("commit", "-q", "--allow-empty", "-m", "chore: start")
        self.git("tag", "v1.0.0")
        feat = self.commit("feat: in rc.1")
        self.git("tag", "v2.0.0-rc.1")
        fix = self.commit("fix: after rc.1")
        self.git("tag", "v2.0.0")
        self.assertEqual(self.notes("v2.0.0").stdout, (
            f"## Features\n\n- {feat} feat: in rc.1\n\n"
            f"## Fixes\n\n- {fix} fix: after rc.1\n"
        ))


if __name__ == "__main__":
    unittest.main()
