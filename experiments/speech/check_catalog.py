#!/usr/bin/env python3
"""Compares every file of the catalog with what Hugging Face has: size and
sha256. Run it after changing src/models/catalog.rs (needs the internet)."""

import json, subprocess, sys, urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

BINARY = Path(__file__).resolve().parents[2] / "target" / "release" / "vocalink"


def problems(model):
    url = f"https://huggingface.co/api/models/{model['repo']}/tree/main?recursive=true"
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
