#!/usr/bin/env python3
"""Compares every file of the catalog with what Hugging Face has at the pinned
revision: size and sha256. Run it after changing src/models/catalog.rs (needs the
internet)."""

import json, re, subprocess, sys, urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BINARY = ROOT / "target" / "release" / "vocalink"
CATALOG = (ROOT / "src" / "models" / "catalog.rs").read_text(encoding="utf-8")
REVISIONS = dict(re.findall(r'repo: "([^"]+)",\s*revision: "([0-9a-f]{40})"', CATALOG))


def problems(model):
    revision = REVISIONS.get(model["repo"])
    if not revision:
        yield "is not pinned to a commit"
        return
    url = f"https://huggingface.co/api/models/{model['repo']}/tree/{revision}?recursive=true"
    there = {f["path"]: f for f in json.load(urllib.request.urlopen(url, timeout=60))}
    for file in model["files"]:
        found = there.get(file["path"])
        if not found:
            yield f"{file['path']} does not exist"
        elif (found["size"], found["lfs"]["oid"]) != (file["bytes"], file["sha256"]):
            yield f"{file['path']} is {found['size']} bytes, sha256 {found['lfs']['oid']}"


models = json.loads(subprocess.check_output([BINARY, "models"]))
bad = 0
with ThreadPoolExecutor(8) as pool:
    for model, found in zip(models, pool.map(lambda m: list(problems(m)), models)):
        bad += len(found)
        print("FAIL" if found else "ok  ", model["id"], *found, sep="  ")
sys.exit(bool(bad))
