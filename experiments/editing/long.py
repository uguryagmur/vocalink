#!/usr/bin/env python3
"""One long text edited to the end by the real program, as a user would live it:
killed once in the middle, and an instruction and a dictation meanwhile.

    PROGRAMS=FOLDER long.py MODEL_ID OUT_FOLDER [--seconds 60]        again until it says "done"
    long.py --text                                                    how long the text is

The text is story.txt and the English passages of tune.txt and final.txt, with
their mistakes: about 8,000 words. Counted like run.py; read with `run.py show`.
"""

import argparse
import http.client
import json
import pathlib
import subprocess
import time
import wave

from run import HERE, App, passages


def text():
    return [p for name in ("story.txt", "tune.txt", "final.txt") for p in passages(HERE / name) if p["lang"] == "en"]


def silence(file):
    """A second of nearly nothing: what is said does not matter, that it is asked first does."""
    with wave.open(str(file), "wb") as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(16000)
        out.writeframes(bytes(32000))
    return file.read_bytes()


def dictate(program, doc, folder):
    """Stores a recording and asks for its words, as the page does; seconds until the answer."""
    began = time.time()
    replies = []
    for method, path, body in (("POST", f"docs/{doc}/recordings", silence(folder / "said.wav")), ("POST", None, b"")):
        path = path or f"transcribe?doc={doc}&n={replies[0]['n']}&lang=en&engine=local&model=nemotron-3.5"
        c = http.client.HTTPConnection("127.0.0.1", program.port, timeout=120)
        c.request(method, "/api/" + path, body, {"x-vocalink": program.secret, "Content-Type": "audio/wav"})
        r = c.getresponse()
        reply = r.read()
        assert r.status == 200, reply
        replies.append(json.loads(reply))
    return time.time() - began, replies[-1]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("model", nargs="?")
    parser.add_argument("folder", nargs="?")
    parser.add_argument("--seconds", type=int, default=60)
    parser.add_argument("--strategy", default="careful")
    parser.add_argument("--story", action="store_true", help="only story.txt")
    parser.add_argument("--first", type=int, help="only so many passages")
    parser.add_argument("--text", action="store_true")
    args = parser.parse_args()
    some = [p for p in text() if not args.story or p["id"].startswith("ferry") and p["id"] != "ferry"]
    some = some[: args.first]
    if args.text:
        print(sum(len(p["flawed"].split()) for p in some), "words,", sum(len(p["mistakes"]) for p in some), "mistakes")
        return
    args.ruleset = "proofreading"
    folder = pathlib.Path(args.folder)
    program = App(folder)
    notes = folder / "run.json"
    if notes.exists():
        run = json.loads(notes.read_text())
    else:
        run = {"doc": program.document("en", [t for p in some for t in p["flawed"].split("\n\n")]), "log": [], "wall": 0, "killed": False, "dictated": False}
        program.begin(run["doc"], args)
    began, state, job = time.time(), {}, None
    say = lambda what: (run["log"].append(what), print(what, flush=True))
    last, seen = None, 0
    while True:
        time.sleep(0.5)
        state = program.ask("GET", f"docs/{run['doc']}/editing?after=1000000")
        job = program.stored(run["doc"]) or job
        here = job and (job["round"], job["next"])
        late = time.time() - began - args.seconds
        if state["state"] in ("done", "failed") or late > 90 or (late > 0 and here != last):
            break
        if late <= 0:
            last = here
        share = state["done"] / max(1, state["words"])
        if share > 0.3 and not run["dictated"]:
            run["dictated"] = True
            seconds, reply = dictate(program, run["doc"], folder)
            say(f"dictation at {state['done']} words: answered in {seconds:.1f} s: {json.dumps(reply)[:150]}")
        if share > 0.4 and not run["killed"]:
            run["killed"] = True
            time.sleep(3)  # in the middle of a piece
            subprocess.run(["kill", "-9", str(program.program.pid)])
            program.program.wait()
            before = json.loads((folder / "data/editing" / run["doc"] / "progress.json").read_text())
            program = App(folder)
            time.sleep(1)
            after = program.stored(run["doc"])
            same = before["changes"] == after["changes"][: len(before["changes"])] and before["next"] <= after["next"]
            say(f"killed at piece {before['next']} of {len(before['pieces'])} with {len(before['changes'])} changes; there again: {same}")
    run["wall"] += time.time() - began
    program.program.kill()
    say(f"{state['state']}: {state['done']} of {state['words']} words, {len(job['changes'])} changes, {len(job['doubted'])} not wanted, "
        f"model {job['seconds']:.0f} s, in all {run['wall']:.0f} s; says {state['seconds_left']} s left; {state['error'] or ''} {state['notes']}")
    notes.write_text(json.dumps(run))
    # Back to passages, for `run.py show`.
    for name, lists in ((args.strategy, ["changes"]), ("without-look", ["changes", "doubted"])):
        block = 0
        with open(f"{folder}-{name}.jsonl", "w", encoding="utf-8") as out:
            read = len(job["texts"]) if state["state"] == "done" or job["round"] == "again" else job["pieces"][job["next"]][0]["block"]
            for p in some:
                paragraphs = p["flawed"].split("\n\n")
                changes = []
                for c in (c for key in lists for c in job[key] if block <= c["p"] < block + len(paragraphs)):
                    start = sum(len(t) + 2 for t in paragraphs[: c["p"] - block]) + len(paragraphs[c["p"] - block].encode()[: c["at"]].decode())
                    changes.append({"start": start, "end": start + len(c["old"]), "new": c["new"], "kind": c["kind"], "why": c["why"]})
                block += len(paragraphs)
                if block > read or job["round"] == "story":
                    break
                out.write(json.dumps({"id": p["id"], "which": "flawed", "lang": "en", "text": p["flawed"], "mistakes": p["mistakes"],
                                      "changes": changes, "seconds": job["seconds"] / max(1, state["done"]) * len(p["flawed"].split())}, ensure_ascii=False) + "\n")


if __name__ == "__main__":
    main()
