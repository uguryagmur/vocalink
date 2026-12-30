#!/usr/bin/env python3
"""Does a pause while dictating end the sentence? Measures `likely` of
vocalink-assistant on texts cut where somebody could stop to think.

    run.py ask MODEL.gguf OUT.jsonl [--part tune|final] [--every 3] [--before 160] [--words 6]
    run.py show OUT.jsonl ... [--margin 2] [--list]

A speech model ends every passage with a full stop and begins the next with a
capital. Here a text is cut at the end of a sentence ("stop"), after a comma
("comma") or between two words ("none"), gets that stop and that capital, and the
question is which was there before. Texts: ../editing/{tune,final}.txt, clean.
Run `ask` under `flock /tmp/vocalink-heavy.lock nice -n 15`.
"""

import argparse
import json
import pathlib
import random
import re
import subprocess
import sys

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE.parent / "editing"))
import run as editing  # noqa: E402

HELPER = pathlib.Path(__import__("os").environ.get("HELPER", HERE.parent.parent / "target/release/vocalink-assistant"))
# As in ui/js/voice/join.js.
BEFORE, WORDS = 300, 8


def lower(word, lang):
    return ("i" if word[0] == "İ" else "ı" if lang == "tr" and word[0] == "I" else word[0].lower()) + word[1:]


def upper(word, lang):
    return ("İ" if lang == "tr" and word[0] == "i" else word[0].upper()) + word[1:]


def cases(part, before=BEFORE, words=WORDS):
    pick = random.Random(7)
    for p in editing.passages(HERE.parent / "editing" / (part + ".txt")):
        text = re.sub(r"\s+", " ", p["clean"])
        seams = {"stop": [], "comma": [], "none": []}
        for m in re.finditer(r"(\w)([.,]?) (?=\w)", text):
            at, mark, after = m.start() + 1, m[2], m.end()
            if mark == "." and not text[after].isupper():
                continue
            seams[{".": "stop", ",": "comma", "": "none"}[mark]].append((at, after))
        for kind, found in seams.items():
            pick.shuffle(found)
            for at, after in found[:4]:
                rest = re.match(r"[^.!?]*[.!?]?", text[after:])[0]
                if at < 25 or len(rest.split()) < 2:
                    continue
                yield {"id": p["id"], "lang": p["lang"], "kind": kind, "before": text[max(0, at - before):at],
                       "after": " ".join(rest.split()[:words])}


def options(case):
    """The ways to go on, as join.js makes them: [how, text]"""
    word = case["after"]
    small, big = lower(word, case["lang"]), upper(word, case["lang"])
    return [["stop", ". " + big], ["comma", ", " + small], ["none", " " + small], ["comma+", ", " + big], ["none+", " " + big]]


def ask(args):
    program = subprocess.Popen([HELPER, args.model, "--context", "4096"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    assert json.loads(program.stdout.readline()).get("ready")
    import time
    with open(args.out, "w", encoding="utf-8") as out:
        for case in list(cases(args.part, args.before, args.words))[::args.every]:
            began = time.time()
            program.stdin.write(json.dumps({"op": "likely", "before": case["before"], "options": [t for _, t in options(case)]}) + "\n")
            program.stdin.flush()
            reply = json.loads(program.stdout.readline())
            case["scores"], case["seconds"] = reply["scores"], round(time.time() - began, 2)
            out.write(json.dumps(case, ensure_ascii=False) + "\n")


def verdict(case, margin):
    names = [n for n, _ in options(case)]
    score = dict(zip(names, case["scores"]))
    best = max((n for n in names if n != "stop"), key=score.get)
    return best if score[best] - score["stop"] > margin else "stop"


def show(args):
    for file in args.files:
        found = [json.loads(line) for line in open(file, encoding="utf-8")]
        print(file, len(found), "cases,", sorted(c["seconds"] for c in found)[len(found) // 2], "s each (median)")
        for margin in args.margin:
            line = []
            for lang in ("en", "de", "tr", None):
                those = [c for c in found if lang in (None, c["lang"])]
                stops = [c for c in those if c["kind"] == "stop"]
                goes = [c for c in those if c["kind"] != "stop"]
                kept = sum(verdict(c, margin) == "stop" for c in stops)
                joined = [c for c in goes if verdict(c, margin) != "stop"]
                small = sum((verdict(c, margin)[-1] == "+") == c["after"][0].isupper() for c in joined)
                mark = sum(verdict(c, margin).rstrip("+") == c["kind"] for c in joined)
                line.append(f"{lang or 'all'}: stops kept {kept}/{len(stops)}, joined {len(joined)}/{len(goes)}, capital right {small}, comma right {mark}")
            print(f"  margin {margin}: " + "; ".join(line))
        if args.list:
            for c in found:
                v = verdict(c, args.margin[0])
                if v.rstrip("+") != c["kind"]:
                    print(f"  {c['kind']} -> {v}: …{c['before'][-60:]} | {c['after']}  {[round(s, 1) for s in c['scores']]}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="do", required=True)
    a = sub.add_parser("ask")
    a.add_argument("model"), a.add_argument("out"), a.add_argument("--part", default="tune", choices=["tune", "final"])
    a.add_argument("--every", type=int, default=1), a.add_argument("--before", type=int, default=BEFORE), a.add_argument("--words", type=int, default=WORDS)
    s = sub.add_parser("show")
    s.add_argument("files", nargs="+"), s.add_argument("--margin", type=float, nargs="+", default=[0, 1, 2, 3]), s.add_argument("--list", action="store_true")
    args = parser.parse_args()
    {"ask": ask, "show": show}[args.do](args)
