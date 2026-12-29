#!/usr/bin/env python3
"""CHANGELOG.md for the next release:  changelog.py X.Y.Z FOLDER > CHANGELOG.md

FOLDER holds released.md (the file on `release`), now.md (on main), before.md (on
main at the last release) and commits.md, for when nobody wrote notes."""

import re
import sys
from pathlib import Path


def entries(text):
    """What stands under "## Next", entry by entry."""
    found = re.search(r"^## Next[ \t]*\n(.*?)(?=^## |\Z)", text, re.S | re.M)
    parts = re.split(r"\n(?=[-*] )|\n\s*\n", found[1]) if found else []
    return [part.strip("\n") for part in parts if part.strip()]


def main():
    version, folder = sys.argv[1], Path(sys.argv[2])
    released, now, before, commits = ((folder / f"{name}.md").read_text() for name in ("released", "now", "before", "commits"))
    published = set(entries(before))
    new = [e for e in entries(now) if e not in published]
    # For the owner to put into plain words before merging.
    section = f"## {version}\n\n" + ("\n".join(new) if new else commits.strip()) + "\n\n"
    released = released or "# What is new in VocalInk\n\n"
    newest = re.search(r"^## ", released, re.M)
    at = newest.start() if newest else len(released)
    sys.stdout.write((released[:at].rstrip("\n") + "\n\n" + section + released[at:]).rstrip("\n") + "\n")


main()
