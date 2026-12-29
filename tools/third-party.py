#!/usr/bin/env python3
"""Writes the licences of everything that is built into the programs:

    python3 tools/third-party.py OUT.txt [TARGET]

Most of these licences ask for their text to be handed on with a program. They
are read from the source packages cargo has already downloaded. It fails when a
package has no licence text and is not on the reviewed list below, so that a new
dependency cannot slip through."""

import json, re, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NAMES = re.compile(r"^(licen[cs]e|copying|notice|copyright|unlicense)([-_. ].*)?$", re.I)
# Also what is packed into a package: the engines bring their own libraries.
DEEP = 6
SKIP = {"target", "tests", "test", "examples", "docs", "node_modules", ".git"}
# Files of our own, not from cargo.
OURS = [("ProseMirror", "MIT", ROOT / "ui/vendor/prosemirror.LICENSE"),
        ("Mermaid", "MIT and BSD-3-Clause", ROOT / "ui/vendor/mermaid.LICENSE"),
        ("Silero VAD", "MIT", ROOT / "assets/silero-vad.LICENSE"),
        # What no package's licence file says.
        ("The Rust standard library", "MIT or Apache-2.0", ROOT / "tools/licences/rust-std.txt"),
        ("llamafile, in llama.cpp", "MIT", ROOT / "tools/licences/llamafile.txt"),
        ("YaRN, in llama.cpp", "MIT", ROOT / "tools/licences/yarn.txt")]
# Built into the programs for Windows only, by the crate webview2-com-sys.
WEBVIEW2 = ("Microsoft WebView2 loader", "BSD-3-Clause", ROOT / "tools/licences/webview2.txt")
# Their packages hold no licence text: looked at, and the licence they name is
# listed with where the source is.
NO_TEXT = {"llama-cpp-2", "dlopen2", "dlopen2_derive", "webview2-com",
           "webview2-com-macros", "webview2-com-sys", "block2", "dispatch2", "objc2",
           "objc2-app-kit", "objc2-core-foundation", "objc2-encode",
           "objc2-exception-helper", "objc2-foundation",
           "objc2-web-kit"}


def texts(folder, depth=0):
    for path in sorted(folder.iterdir()):
        if path.is_dir():
            if depth < DEEP and path.name not in SKIP:
                yield from texts(path, depth + 1)
        elif NAMES.match(path.name) and path.suffix not in {".rs", ".py", ".html", ".json"} and path.stat().st_size < 200_000:
            text = path.read_text(encoding="utf-8", errors="replace").strip()
            if text:
                yield text


def packages(target):
    host = target or next(line.split()[1] for line in subprocess.check_output(["rustc", "-vV"], text=True).splitlines() if line.startswith("host:"))
    data = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--all-features", "--filter-platform", host], cwd=ROOT, text=True))
    ours = set(data["workspace_members"])
    # Only what ends up in the programs: not what the build or the tests use.
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    todo, used = list(ours), set()
    while todo:
        id = todo.pop()
        if id in used:
            continue
        used.add(id)
        todo += [d["pkg"] for d in nodes[id]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    return sorted((p for p in data["packages"] if p["id"] in used - ours), key=lambda p: (p["name"], p["version"]))


def main(out, target=None):
    by_text, missing = {}, []
    built_in = packages(target)
    for p in built_in:
        name = f"{p['name']} {p['version']} ({p['license'] or 'see its licence file'})"
        found = list(texts(Path(p["manifest_path"]).parent))
        if not found and (p["name"] not in NO_TEXT or not p["license"]):
            missing.append(name)
        for text in found or [f"No licence text in the package. Licence: {p['license']}. Source: {p['repository'] or 'crates.io'}"]:
            by_text.setdefault(text, []).append(name)
    webview2 = [WEBVIEW2] if any(p["name"] == "webview2-com-sys" for p in built_in) else []
    for name, licence, path in OURS + webview2:
        by_text.setdefault(path.read_text(encoding="utf-8").strip(), []).append(f"{name} ({licence})")
    if missing:
        raise SystemExit("no licence text for: " + ", ".join(missing) + " (look, then add to NO_TEXT)")
    line = "=" * 78
    parts = ["VocalInk is free software under the GPL, version 3 or later (see LICENSE).\n"
             "It contains the following software by others, under the licences below."]
    for text, names in sorted(by_text.items(), key=lambda x: x[1][0]):
        parts.append("\n".join([line, *sorted(set(names)), line, "", text]))
    Path(out).write_text("\n\n".join(parts) + "\n", encoding="utf-8")
    print(f"{len(by_text)} licence texts in {out}")


if __name__ == "__main__":
    main(*sys.argv[1:3])
