#!/usr/bin/env python3
"""Asks whether anything built into VocalInk has a known vulnerability:

    python3 tools/audit.py

The crates by `cargo audit` (RustSec); the JavaScript in ui/vendor and the
llama.cpp that llm/ builds by api.osv.dev. Fails on anything that is not in
tools/audit-accepted.txt. Needs the internet, `cargo install cargo-audit` and
`cargo fetch`; .github/workflows/audit.yml runs it every week."""

import json, re, subprocess, sys, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def accepted():
    """id -> reason. An id without a reason is a mistake."""
    lines = (ROOT / "tools/audit-accepted.txt").read_text(encoding="utf-8").splitlines()
    pairs = [line.split(None, 1) for line in lines if line.strip() and not line.startswith("#")]
    bare = [p[0] for p in pairs if len(p) < 2]
    if bare:
        raise SystemExit("accepted without a reason: " + ", ".join(bare))
    return dict(pairs)


def npm():
    """(name, version) of the vendored packages, from their licence files."""
    vendor = ROOT / "ui/vendor"
    found = re.findall(r"^  (\S+) (\d\S*) \(", (vendor / "prosemirror.LICENSE").read_text(encoding="utf-8"), re.M)
    mermaid = re.search(r"^Mermaid (\d\S*) ", (vendor / "mermaid.LICENSE").read_text(encoding="utf-8"), re.M)
    if not found or not mermaid:
        raise SystemExit("ui/vendor: the licence files no longer name the versions")
    return found + [("mermaid", mermaid[1])]


def llama_commit():
    """The llama.cpp inside the crate that cargo has downloaded."""
    data = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked"], cwd=ROOT, text=True))
    crate = next(p for p in data["packages"] if p["name"] == "llama-cpp-sys-2")
    source = Path(crate["manifest_path"]).parent / "llama.cpp"
    return subprocess.check_output(["git", "-C", str(source), "rev-parse", "HEAD"], text=True).strip()


def osv(query):
    body = json.dumps(query).encode()
    for attempt in range(5):
        try:
            with urllib.request.urlopen("https://api.osv.dev/v1/query", body, timeout=60) as answer:
                return json.load(answer).get("vulns", [])
        except OSError:
            if attempt == 4:
                raise
            time.sleep(5)


def main():
    known = accepted()
    asked = [(f"{name} {version}", {"package": {"name": name, "ecosystem": "npm"}, "version": version}) for name, version in npm()]
    commit = llama_commit()
    asked.append((f"llama.cpp {commit[:8]}", {"commit": commit}))
    hits = []
    for what, query in asked:
        for v in osv(query):
            if not {v["id"], *v.get("aliases", [])} & known.keys():
                hits.append(f"{what}: {v['id']} https://osv.dev/{v['id']} {v.get('summary', '')}")
    print(f"osv.dev: asked about {len(asked)}, {len(hits)} to look at")
    for hit in hits:
        print(hit)
    ignore = [arg for id in known if id.startswith("RUSTSEC-") for arg in ("--ignore", id)]
    crates = subprocess.run(["cargo", "audit", *ignore], cwd=ROOT).returncode
    sys.exit(1 if hits or crates else 0)


if __name__ == "__main__":
    main()
