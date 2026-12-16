#!/usr/bin/env python3
"""Tests bump-version.py's version order and its AppStream releases.

    python3 packaging/bump_version_test.py
"""

import importlib.util
import sys
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "bump_version", Path(__file__).resolve().parent / "bump-version.py")
bump = importlib.util.module_from_spec(SPEC)
# Loading it would otherwise leave a __pycache__ in packaging/.
sys.dont_write_bytecode = True
SPEC.loader.exec_module(bump)


def releases(*versions: str) -> str:
    lines = "".join(f'    <release version="{v}" date="2026-01-01"/>\n' for v in versions)
    return f"<component>\n  <releases>\n{lines}  </releases>\n</component>\n"


class Versions(unittest.TestCase):
    def test_versions_are_ordered_as_semver_orders_them(self) -> None:
        ordered = [
            "1.2.10",
            "2.0.0-alpha.1",
            "2.0.0-alpha.2",
            "2.0.0-beta.1",
            "2.0.0-rc.1",
            "2.0.0-rc.2",
            "2.0.0-rc.10",
            "2.0.0",
            "2.0.1",
            "10.0.0",
        ]
        self.assertEqual(sorted(reversed(ordered), key=bump.parse), ordered)

    def test_other_spellings_are_refused(self) -> None:
        for version in ["v2.0.0", "2.0", "2.0.0-RC1", "2.0.0-rc", "2.0.0-rc.1.2", "2.0.0-pre.1"]:
            with self.subTest(version), self.assertRaises(SystemExit):
                bump.parse(version)


class Releases(unittest.TestCase):
    def test_a_release_goes_on_top(self) -> None:
        self.assertEqual(
            bump.with_release(releases("1.2.10"), "2.0.0-rc.1", "2026-02-01"),
            releases("2.0.0-rc.1", "1.2.10").replace(
                '"2.0.0-rc.1" date="2026-01-01"', '"2.0.0-rc.1" date="2026-02-01"'),
        )

    def test_a_final_release_replaces_its_own_pre_releases_only(self) -> None:
        before = releases("2.0.0-rc.2", "2.0.0-rc.1", "12.0.0-rc.1", "1.2.10")
        after = bump.with_release(before, "2.0.0", "2026-01-01")
        self.assertEqual(after, releases("2.0.0", "12.0.0-rc.1", "1.2.10"))

    def test_a_listed_release_is_refused(self) -> None:
        with self.assertRaises(SystemExit):
            bump.with_release(releases("2.0.0-rc.1"), "2.0.0-rc.1", "2026-01-01")


if __name__ == "__main__":
    unittest.main()
