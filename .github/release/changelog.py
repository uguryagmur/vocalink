#!/usr/bin/env python3
"""CHANGELOG.md for the next release:  changelog.py X.Y.Z FOLDER > CHANGELOG.md

FOLDER holds released.md (the file on `release`), now.md (on main), before.md (on
main at the last release) and commits.md, for when nobody wrote notes."""

import re
import sys
from pathlib import Path

# A line such as **Fixed**, which says what the entries under it are.
HEADING = re.compile(r"^\*\*[^*\n]+\*\*[ \t]*$", re.M)


def entries(text):
    """What stands under "## Next", entry by entry, each with its heading or ""."""
    found = re.search(r"^## Next[ \t]*\n(.*?)(?=^## |\Z)", text, re.S | re.M)
    # A heading is a part of its own, with or without blank lines around it.
    body = HEADING.sub(lambda h: f"\n{h[0]}\n\n", found[1]) if found else ""
    heading, result = "", []
    for part in re.split(r"\n(?=[-*] )|\n\s*\n", body):
        part = part.strip("\n")
        if HEADING.fullmatch(part):
            heading = part.rstrip()
        elif part.strip():
            result.append((heading, part))
    return result


def add(section, new):
    """`section` (what stands under "## X.Y.Z") with `new` under their headings."""
    groups = {}
    for heading, entry in new:
        groups.setdefault(heading, []).append(entry)
    section = section.strip("\n")
    for heading, added in groups.items():
        added = "\n".join(added)
        first = HEADING.search(section)
        own = heading and re.search(rf"^{re.escape(heading)}[ \t]*$", section, re.M)
        if own:
            # At the end of what stands under it already.
            after = HEADING.search(section, own.end())
            at = after.start() if after else len(section)
        elif not heading and first:
            # Before the headings, or it would seem to belong to the last one.
            at = first.start()
        else:
            at = len(section)
            if heading:
                added = f"{heading}\n\n{added}"
        head, tail = section[:at].rstrip("\n"), section[at:]
        # A list goes on without a gap; anything else gets a blank line.
        gap = "\n" if re.search(r"(^|\n)[-*] [^\n]*(\n[ \t]+[^\n]*)*$", head) and re.match(r"[-*] ", added) else "\n\n"
        section = "\n\n".join(p for p in ((head + gap + added) if head else added, tail) if p)
    return section


def main():
    version, folder = sys.argv[1], Path(sys.argv[2])
    released, now, before, commits = ((folder / f"{name}.md").read_text() for name in ("released", "now", "before", "commits"))
    published = {entry for _, entry in entries(before)}
    new = [(heading, entry) for heading, entry in entries(now) if entry not in published]
    released = released or "# What is new in VocalInk\n\n"
    # A release that published nothing has its section already: it is added to.
    old = re.search(rf"^## {re.escape(version)}(?: [^\n]*)?\n(.*?)(?=^## |\Z)", released, re.S | re.M)
    if old:
        start, end = old.span(1)
        body = add(old[1], new)
    else:
        newest = re.search(r"^## ", released, re.M)
        start = end = newest.start() if newest else len(released)
        # For the owner to put into plain words before merging.
        body = f"## {version}\n\n" + (add("", new) or commits.strip())
    head, tail = released[:start].rstrip("\n"), released[end:]
    sys.stdout.write("\n\n".join(p for p in (head, body, tail) if p).rstrip("\n") + "\n")


main()
