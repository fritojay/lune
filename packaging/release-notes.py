#!/usr/bin/env python3
"""Prints release notes from the commits since the last release tag.

    release-notes.py          commits after the newest v* tag before HEAD
    release-notes.py v1.2.3   ...before that tag, for its own notes

A final release's notes skip pre-release tags, so v2.0.0 lists everything
since the last final release; v2.0.0-rc.2 lists what came after v2.0.0-rc.1.

Lists feat, fix, and perf commits, oldest first, as their short SHA (which
GitHub links) and subject. Other types are left out, and so are subjects
that aren't Conventional Commits, which are named on stderr.
"""

import re
import subprocess
import sys

SECTIONS = {"feat": "Features", "fix": "Fixes", "perf": "Performance"}
CONVENTIONAL = re.compile(r"([a-z]+)(?:\([^)]*\))?!?: ")


def git(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(["git", *args], capture_output=True, text=True)


def last_tag(ref: str, final: bool) -> str | None:
    skip = ["--exclude", "v*-*"] if final else []
    found = git("describe", "--tags", "--abbrev=0", "--match", "v*", *skip, f"{ref}^")
    return found.stdout.strip() if found.returncode == 0 else None


def main() -> None:
    args = sys.argv[1:]
    if len(args) > 1:
        sys.exit(__doc__)
    ref = args[0] if args else "HEAD"
    since = last_tag(ref, final=bool(args) and "-" not in ref)
    log = git("log", "--reverse", "--no-merges", "--format=%h%x00%s",
              f"{since}..{ref}" if since else ref)
    if log.returncode != 0:
        sys.exit(log.stderr.strip())

    sections: dict[str, list[str]] = {section: [] for section in SECTIONS.values()}
    for line in log.stdout.splitlines():
        sha, subject = line.split("\0", 1)
        match = CONVENTIONAL.match(subject)
        if not match:
            print(f"left out, not a Conventional Commit: {sha} {subject}", file=sys.stderr)
        elif match[1] in SECTIONS:
            sections[SECTIONS[match[1]]].append(f"- {sha} {subject}")

    listed = [f"## {title}\n\n" + "\n".join(lines)
              for title, lines in sections.items() if lines]
    if listed:
        print("\n\n".join(listed))
    else:
        print(f"no feat, fix, or perf commits since {since or 'the first commit'}", file=sys.stderr)


if __name__ == "__main__":
    main()
