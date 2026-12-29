#!/usr/bin/env python3
"""Writes site/models.json, what the website's model picker knows:
    python3 tests/site/models.py      (needs a built target/release/vocalink)

The models come from `vocalink models`, the names of the languages from the
source. tests/site/run.py fails when the file is out of date
and compares the picker's answers with the program's."""

import json, re, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
OUT = ROOT / "site" / "models.json"


def source(path):
    return (ROOT / "src" / path).read_text(encoding="utf-8")


def build(binary=ROOT / "target" / "release" / "vocalink"):
    listed = json.loads(subprocess.run([binary, "models"], check=True, capture_output=True, text=True).stdout)
    # The program's own order: the assistant that is recommended is the first that fits.
    keep = ("id", "name", "purpose", "own", "cached", "languages", "note", "needs_gpu",
            "from_gb", "from_gb_cpu")
    models = [{**{k: m[k] for k in keep}, "bytes": sum(f["bytes"] for f in m["files"])}
              for m in listed if not m["retired"]]
    names = re.findall(r'code: "(\w+)",\s*name: "([^"]+)",\s*native: "([^"]+)"', source("languages.rs"))
    return {
        "languages": [{"code": c, "name": n, "native": v} for c, n, v in names],
        "models": models,
    }


if __name__ == "__main__":
    OUT.write_text(json.dumps(build(), ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    print(f"wrote {OUT.relative_to(ROOT)}")
