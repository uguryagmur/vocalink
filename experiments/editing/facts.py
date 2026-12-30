#!/usr/bin/env python3
"""What the editor of `house` notes about the pieces of a text (facts.txt).

    facts.py MODEL.gguf book.txt [--part 1/2] [--only 1,4]

Prints the notes and facts of each piece, to be read by a person. Loads a model:
run it under `flock /tmp/vocalink-heavy.lock nice -n 15`.
"""

import argparse
import re

from run import ROOT, WORDS, Helper, passages, pieces

parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
parser.add_argument("model")
parser.add_argument("file")
parser.add_argument("--part", default="1/1")
parser.add_argument("--only", default="")
args = parser.parse_args()
source = (ROOT / "src/editing/questions.rs").read_text(encoding="utf-8")
# The sentence that asks for the note, from the code itself.
told = re.search(r'pub fn tell\(.*?format!\(\s*"(.*?)"\s*\)', source, re.S)[1]
told = re.sub(r"\\\n\s*", "", told).replace('\\"', '"').replace("{language}", "English") + (WORDS / "facts.txt").read_text(encoding="utf-8")
text = lambda n: {"type": "string", "maxLength": n}
fact = {"who": text(40), "fact": text(80)}
schema = {"type": "object", "properties": {"note": text(300), "facts": {"type": "array", "maxItems": 8, "items": {
    "type": "object", "properties": fact, "required": list(fact), "additionalProperties": False}}}, "required": ["note", "facts"], "additionalProperties": False}
whole = "\n\n".join(p["flawed"] for p in passages(args.file)).split("\n\n")
found, size = [[]], 0
for p in whole:
    found[-1].append(p)
    if sum(len(x.split()) for x in found[-1]) >= 300:
        found.append([])
part, of = map(int, args.part.split("/"))
helper = Helper(args.model)
for n, piece in list(enumerate(p for p in found if p))[part - 1 :: of]:
    if args.only and str(n) not in args.only.split(","):
        continue
    value = helper.ask(op="edit", instruction=told,  text="\n\n".join(piece), schema=schema)["value"]
    print(f"\n{n}: {value['note']}")
    for f in value["facts"]:
        print(f"   {f['who']}: {f['fact']}")
