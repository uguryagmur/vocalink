#!/usr/bin/env python3
"""Writes site/models.json, what the website's model picker knows:
    python3 tests/site/models.py      (needs a built target/release/vocalink)

Ids, names, sizes and memory come from `vocalink models`. That does not print
languages, error rates or what a model is recommended for, so those are read
from the catalog's source. tests/site/run.py fails when the file is out of date
and compares the picker's answers with the program's."""

import json, re, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
OUT = ROOT / "site" / "models.json"


def source(path):
    return (ROOT / "src" / path).read_text(encoding="utf-8")


def catalog():
    """The fields of each `ModelSpec { … }` that the program does not print."""
    found = {}
    for block in source("models/catalog.rs").split("ModelSpec {")[1:]:
        def field(name):
            return re.search(rf"\b{name}: ([^\n]*),\n", block).group(1)

        rates = re.search(r"languages: Languages::Measured\(&\[(.*?)\]\)", block, re.S)
        found[json.loads(field("id"))] = {
            "languages": {code: float(rate) for code, rate in re.findall(r'\("(\w+)", ([\d.]+)\)', rates[1])}
            if rates else None,
            "note": json.loads(field("note")),
            "retired": field("retired") == "true",
            "needs_gpu": field("needs_gpu") == "true",
            "from_gb": int(field("from_gb")),
        }
    return found


def build(binary=ROOT / "target" / "release" / "vocalink"):
    listed = json.loads(subprocess.run([binary, "models"], check=True, capture_output=True, text=True).stdout)
    more = catalog()
    if sorted(m["id"] for m in listed) != sorted(more):
        raise SystemExit("FAIL the built program and src/models/catalog.rs differ: cargo build --release")
    # The catalog's own order: the assistant that is recommended is the first that fits.
    listed.sort(key=lambda m: list(more).index(m["id"]))
    models = [
        {"id": m["id"], "name": m["name"], "purpose": m["purpose"], "memory": m["memory"],
         "bytes": sum(f["bytes"] for f in m["files"]), **more[m["id"]]}
        for m in listed
    ]
    names = re.findall(r'code: "(\w+)",\s*name: "([^"]+)",\s*native: "([^"]+)"', source("languages.rs"))
    return {
        "languages": [{"code": c, "name": n, "native": v} for c, n, v in names],
        "models": [m for m in models if not m["retired"]],
    }


if __name__ == "__main__":
    OUT.write_text(json.dumps(build(), ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    print(f"wrote {OUT.relative_to(ROOT)}")
