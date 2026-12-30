#!/usr/bin/env python3
"""Does the editor ask about contradictions, and only about those?

    questions.py MODEL.gguf OUT.jsonl [--part 1/2]     asks about questions.txt
    questions.py --show OUT.jsonl ... [--margin -2]

Asks the model program directly with the words of src/editing/words. Loads a
model: run it under `flock /tmp/vocalink-heavy.lock nice -n 15`.
"""

import argparse
import json
import pathlib
import re
import time

from run import LANGUAGES, WORDS, Helper

FILE = pathlib.Path(__file__).with_name("questions.txt")


def cases():
    for part in FILE.read_text(encoding="utf-8").split("\n## ")[1:]:
        head, known, before, body = part.split("\n", 3)
        name, wanted = head.split(" ", 1)
        yield {"id": name, "wanted": [] if wanted == "-" else wanted[1:].split("|"), "known": known[7:], "before": before[8:],
               "paragraphs": body.strip().split("\n\n"), "lang": "de" if "ß" in body or " und " in body else "en"}


def ask(args):
    words = lambda name: (WORDS / name).read_text(encoding="utf-8")
    helper = Helper(args.model)
    text = lambda n: {"type": "string", "maxLength": n}
    part, of = map(int, args.part.split("/"))
    with open(args.files[0], "w", encoding="utf-8") as out:
        for c in list(cases())[part - 1 :: of]:
            language = LANGUAGES[c["lang"]]
            shown = f"What the text said earlier: {c['known']}\nLanguage: {language}. Write each \"why\" in {language}.\nWhat happened before: {c['before']}"
            shown += "".join(f"\n\n[{i + 1}] {p}" for i, p in enumerate(c["paragraphs"]))
            began = time.time()
            item = {"at": {"type": "integer", "minimum": 1, "maximum": len(c["paragraphs"])}, "words": text(200), "question": text(220)}
            reply = helper.ask(op="edit", instruction=words("wonder.txt"), examples=json.loads(words("wonder_examples.json")), text=shown, schema={
                "type": "object", "properties": {"questions": {"type": "array", "maxItems": 2, "items": {
                    "type": "object", "properties": item, "required": list(item), "additionalProperties": False}}},
                "required": ["questions"], "additionalProperties": False})
            c["asked"] = reply.get("value", {}).get("questions", [])
            for q in c["asked"]:
                q["there"] = c["paragraphs"][q["at"] - 1].count(q["words"].strip("“”\"… ")) == 1
                q["scores"] = helper.ask(op="choose", instruction=words("stands.txt"), examples=json.loads(words("stands_examples.json")),
                                         texts=[f"{shown}\n\nThe question, about “{q['words']}”: {q['question']}"], options=["A", "B", "C"])["scores"][0]
            c["seconds"] = time.time() - began
            out.write(json.dumps(c, ensure_ascii=False) + "\n")
            out.flush()


def show(args):
    rows = [json.loads(line) for f in args.files for line in open(f, encoding="utf-8")]
    ahead = lambda q: q["scores"][0] - max(q["scores"][1:])
    for margin in (None, args.margin):
        kept = lambda c: [q for q in c["asked"] if q["there"] and q["question"].strip().endswith("?") and (margin is None or ahead(q) > margin)]
        near = lambda c: any(re.search(re.escape(w), q["words"] + " " + q["question"], re.I) for q in kept(c) for w in c["wanted"])
        wrong = [c for c in rows if c["wanted"]]
        clean = [c for c in rows if not c["wanted"]]
        print(f"margin {margin}: contradictions asked about {sum(map(near, wrong))}/{len(wrong)}, needless questions {sum(len(kept(c)) for c in clean)} in {len(clean)} pieces")
    print(f"{sum(c['seconds'] for c in rows) / len(rows):.0f} s each")
    for c in rows:
        print(c["id"], "!" if c["wanted"] else "-", *[f"\n    {ahead(q):5.1f} {'' if q['there'] else 'NOT THERE '}[{q['words']}] {q['question']}" for q in c["asked"]])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--show", action="store_true")
    parser.add_argument("--part", default="1/1")
    parser.add_argument("--margin", type=float, default=-2)
    parser.add_argument("model", nargs="?")
    parser.add_argument("files", nargs="*")
    args = parser.parse_args()
    if args.show:
        args.files = [args.model, *args.files]
        show(args)
    else:
        ask(args)
