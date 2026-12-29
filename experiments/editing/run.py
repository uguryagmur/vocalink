#!/usr/bin/env python3
"""Measures the editor on texts whose mistakes are known.

    run.py compare MODEL.gguf tune.txt OUT.jsonl [--as list|rewrite] [--words 350] [--part 1/4] [--only clean|flawed]
    run.py look MODEL.gguf OUT.jsonl OUT2.jsonl       only the second look, at stored changes
    run.py app MODEL_ID tune.txt FOLDER [--strategy careful] [--ruleset proofreading] [--part 1/2] [--seconds 75]
    run.py show OUT.jsonl ... [--list] [--margin X]

`compare` asks the model program directly, to choose how to ask; `app` starts the
real program with a folder of its own and edits through its HTTP interface, which
is what the numbers in RESULTS.md are from. Whatever loads a model runs under
`flock /tmp/vocalink-heavy.lock nice -n 15`.

A change that touches a mistake and gives the right form is a repair. Any other
change in a passage counts as needless; `show --list` prints them, because only a
reader can tell a harmless one from one that spoils the sentence.
"""

import argparse
import difflib
import http.client
import json
import math
import os
import pathlib
import re
import socket
import subprocess
import sys
import time

HERE = pathlib.Path(__file__).parent
ROOT = HERE.parent.parent
WORDS = pathlib.Path(os.environ.get("WORDS", ROOT / "src/editing/words"))
# A copy of the two programs, so that a build does not change them in the middle of a run.
PROGRAMS = pathlib.Path(os.environ.get("PROGRAMS", ROOT / "target/release"))
LANGUAGES = {"en": "English", "de": "German", "tr": "Turkish"}
KINDS = ["spelling", "grammar", "punctuation", "wording", "clarity", "repetition", "consistency", "style"]
MARK = re.compile(r"\{([^{}]*?)=>([^{}]*?)\}")
SLOP = ("delve", "tapestry", "testament", "underscore", "intricate", "seamless", "vibrant", "pivotal", "crucial", "moreover",
        "furthermore", "additionally", "leverage", "robust", "foster", "showcase", "realm", "nuanced", "landscape", "elevate")


def passages(file):
    """id, language, source, the clean text, the flawed one, [(start, end, right forms)] in the flawed one"""
    for part in ("\n" + pathlib.Path(file).read_text(encoding="utf-8")).split("\n## ")[1:]:
        head, body = part.split("\n", 1)
        name, lang, source = head.split()
        body = body.strip()
        flawed, clean, mistakes, at = "", "", [], 0
        for m in MARK.finditer(body):
            flawed += body[at:m.start()]
            clean += body[at:m.start()] + m[2].split("|")[0]
            mistakes.append((len(flawed), len(flawed) + len(m[1]), m[2].split("|")))
            flawed += m[1]
            at = m.end()
        yield {"id": name, "lang": lang, "source": source, "clean": clean + body[at:], "flawed": flawed + body[at:], "mistakes": mistakes}


def tasks(args):
    found = [p for p in passages(args.file) if args.lang in (None, p["lang"])]
    if args.part:
        part, of = map(int, args.part.split("/"))
        found = found[part - 1 :: of]
    if args.join:
        # Two passages asked about at once: what a longer piece does.
        english = [p for p in found if p["lang"] == "en"]
        found = []
        for a, b in zip(english[::2], english[1::2]):
            at = len(a["flawed"]) + 2
            found.append({**a, "id": a["id"] + "+" + b["id"], "clean": a["clean"] + "\n\n" + b["clean"], "flawed": a["flawed"] + "\n\n" + b["flawed"],
                          "mistakes": a["mistakes"] + [(s + at, e + at, r) for s, e, r in b["mistakes"]]})
    for p in found:
        for which in ("flawed", "clean"):
            if args.only in (None, which):
                yield p, which


# --- asking the model program directly ---

class Helper:
    def __init__(self, model):
        self.program = subprocess.Popen([PROGRAMS / "vocalink-assistant", model, "--context", "8192"],
                                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
        assert json.loads(self.program.stdout.readline()).get("ready")

    def ask(self, **question):
        self.program.stdin.write(json.dumps(question) + "\n")
        self.program.stdin.flush()
        return json.loads(self.program.stdout.readline())


def instruction(form):
    text = (WORDS / "propose.txt").read_text(encoding="utf-8")
    rules = (WORDS / "proofreading.txt").read_text(encoding="utf-8").strip()
    text = text.replace("{rules}", rules).replace("{level}", "only what is wrong. A sentence that is correct stays as it is, also when you would write it differently.")
    if form == "rewrite":
        text = text.split('"changes" has')[0].replace("list the changes it needs, as JSON", "give it back with the changes it needs, as JSON").replace(
            "Then the list is empty.", "Then copy them exactly.") + '"paragraphs": every paragraph in order, whole, without its number.'
    return text


def examples(form, lang):
    for i, e in enumerate(json.loads((WORDS / "examples.json").read_text(encoding="utf-8"))):
        if (e["lang"] != "en") if lang == "en" else i == 0:
            continue
        if form == "list":
            yield e["text"], json.dumps({"changes": e["changes"]}, ensure_ascii=False)
        else:
            paragraphs = [p.split("] ", 1)[1] for p in e["text"].split("\n\n")[1:]]
            for c in e["changes"]:
                paragraphs[c["at"] - 1] = paragraphs[c["at"] - 1].replace(c["is"], c["should"])
            yield e["text"], json.dumps({"paragraphs": paragraphs}, ensure_ascii=False)


def schema(form, count):
    string = lambda n: {"type": "string", "maxLength": n}
    if form == "rewrite":
        return {"type": "object", "properties": {"paragraphs": {"type": "array", "items": {"type": "string"}, "minItems": count, "maxItems": count}},
                "required": ["paragraphs"], "additionalProperties": False}
    change = {"at": {"type": "integer", "minimum": 1, "maximum": count}, "is": string(200), "kind": {"enum": KINDS}, "should": string(200), "why": string(120)}
    return {"type": "object", "properties": {"changes": {"type": "array", "maxItems": 20, "items": {
        "type": "object", "properties": change, "required": list(change), "additionalProperties": False}}},
        "required": ["changes"], "additionalProperties": False}


def split(text):
    return re.findall(r"\s+|\w+|[^\w\s]", text)


def smallest(old, new):
    """The differing words of two versions: (start in old, end in old, new words)"""
    a, b = split(old), split(new)
    at = [0]
    for t in a:
        at.append(at[-1] + len(t))
    out = []
    for tag, i, j, k, l in difflib.SequenceMatcher(None, a, b, autojunk=False).get_opcodes():
        if tag != "equal":
            if out and i - out[-1][3] <= 1:  # only a space between
                s, _, new_words, last = out[-1]
                out[-1] = (s, at[j], new_words + "".join(a[last:i]) + "".join(b[k:l]), j)
            else:
                out.append((at[i], at[j], "".join(b[k:l]), j))
    return [(s, e, n) for s, e, n, _ in out]


def pieces(text, words):
    """Runs of paragraphs of about that many words, with where each starts."""
    out, count, at = [[]], 0, 0
    for p in text.split("\n\n"):
        n = len(p.split())
        if out[-1] and count + n > words:
            out.append([])
            count = 0
        out[-1].append((at, p))
        count += n
        at += len(p) + 2
    return out


def propose(helper, p, text, form, words):
    changes, dropped = [], 0
    for piece in pieces(text, words):
        user = "Language: {0}. Write each \"why\" in {0}.\n\n".format(LANGUAGES[p["lang"]]) + "\n\n".join(f"[{i}] {t}" for i, (_, t) in enumerate(piece, 1))
        reply = helper.ask(op="edit", instruction=instruction(form), examples=list(examples(form, p["lang"])), text=user, schema=schema(form, len(piece)))
        if "value" not in reply:
            print(reply, file=sys.stderr)
            continue
        if form == "rewrite":
            for (at, old), new in zip(piece, reply["value"]["paragraphs"]):
                changes += [{"start": at + s, "end": at + e, "new": n, "kind": "", "why": ""} for s, e, n in smallest(old, new)]
            continue
        for c in reply["value"]["changes"]:
            at, old = piece[c["at"] - 1]
            if old.count(c["is"]) != 1 or not c["is"]:
                dropped += 1
                continue
            at += old.index(c["is"])
            changes += [{"start": at + s, "end": at + e, "new": n, "kind": c["kind"], "why": c["why"]} for s, e, n in smallest(c["is"], c["should"])]
    return changes, dropped


LOOKS = {
    # name: (file, options, examples)
    "three": ("choose_mistakes.txt", ["A", "B", "C"], []),
    "style": ("choose_style.txt", ["A", "B", "C"], json.loads((WORDS / "choose_style_examples.json").read_text(encoding="utf-8"))),
    "shown": ("choose_mistakes.txt", ["A", "B", "C"], json.loads((WORDS / "choose_examples.json").read_text(encoding="utf-8"))),
}


def second_look(helper, text, c, look="three"):
    """How much likelier the new version is than the better of the other answers, in both orders."""
    start = max(text.rfind("\n\n", 0, c["start"]) + 2 if "\n\n" in text[: c["start"]] else 0, 0)
    end = text.find("\n\n", c["end"])
    end = len(text) if end < 0 else end
    # The sentences around it.
    before, after = text[start:c["start"]], text[c["end"]:end]
    if len(before) > 250:
        cut = re.search(r"[.!?…]\W* ", before[-250:])
        before = before[-250:][cut.end():] if cut else before[-250:]
    if len(after) > 250:
        cut = list(re.finditer(r"[.!?…]\W* ", after[:250]))
        after = after[: cut[-1].start() + 1] if cut else after[:250]
    old = text[c["start"]:c["end"]]
    w = lambda t, n: " ".join(t.split(" ")[-n:]), lambda t, n: " ".join(t.split(" ")[:n])
    show = lambda v: f"“{w[0](before, 3)}{v}{w[1](after, 3)}”"
    texts = []
    for a, b in ((old, c["new"]), (c["new"], old)):
        texts.append(f"A: {before}{a}{after}\n\nB: {before}{b}{after}\n\nThe difference: A has {show(a)}, B has {show(b)}.")
    file, options, shown = LOOKS[look]
    first, second = helper.ask(op="choose", instruction=(WORDS / file).read_text(encoding="utf-8"), examples=shown, texts=texts, options=options)["scores"]
    return [first[1] - max(first[:1] + first[2:]), second[0] - max(second[1:])]


def look_again(args):
    """The second look alone, at changes that were stored."""
    helper = Helper(args.model)
    rows = [json.loads(l) for l in open(args.file, encoding="utf-8")]
    with open(args.out, "w", encoding="utf-8") as out:
        for row in rows:
            began = time.time()
            for c in row["changes"]:
                c["kind_of"] = verdict(row, c)[0]
                c["margins"] = second_look(helper, row["text"], c, args.look)
            row["second"] = time.time() - began
            out.write(json.dumps(row, ensure_ascii=False) + "\n")


def stored(file):
    file = pathlib.Path(file)
    return [json.loads(l) for l in file.read_text(encoding="utf-8").splitlines()] if file.exists() else []


def compare(args):
    # A run that was cut short goes on where it was.
    done = {(r["id"], r["which"]) for r in stored(args.out)}
    helper = Helper(args.model)
    with open(args.out, "a", encoding="utf-8") as out:
        for p, which in tasks(args):
            if (p["id"], which) in done:
                continue
            began = time.time()
            changes, dropped = propose(helper, p, p[which], args.form, args.words)
            seconds = time.time() - began
            began = time.time()
            for c in changes if args.look else []:
                c["margins"] = second_look(helper, p[which], c, args.look)
            out.write(json.dumps({"id": p["id"], "which": which, "lang": p["lang"], "text": p[which], "mistakes": p["mistakes"], "changes": changes,
                                  "dropped": dropped, "seconds": seconds, "second": time.time() - began}, ensure_ascii=False) + "\n")
            out.flush()


# --- the real program ---

class App:
    """vocalink on a free port with its data in `folder`, which stays."""

    def __init__(self, folder):
        self.folder = pathlib.Path(folder)
        models = self.folder / "models"
        models.mkdir(parents=True, exist_ok=True)
        for place in (ROOT / "data/models", pathlib.Path.home() / ".cache/vocalink-models"):
            for file in place.glob("*.gguf"):
                if not (models / file.name).exists():
                    (models / file.name).symlink_to(file)
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            self.port = s.getsockname()[1]
        self.program = subprocess.Popen([PROGRAMS / "vocalink", "--browser", "--no-open", "--port", str(self.port), "--data", self.folder / "data",
                                         "--models", models], stdout=subprocess.PIPE, text=True)
        self.secret = re.search(r"k=(\w+)", self.program.stdout.readline())[1]

    def ask(self, method, path, body=None):
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=60)
        c.request(method, "/api/" + path, json.dumps(body or {}), {"x-vocalink": self.secret, "Content-Type": "application/json"})
        r = c.getresponse()
        reply = json.loads(r.read())
        assert r.status == 200, reply
        return reply

    def document(self, lang, paragraphs):
        return self.ask("POST", "docs", {"title": "Test", "settings": {"lang": lang}, "blocks": [{"style": "p", "runs": [{"text": p}]} for p in paragraphs]})["id"]

    def begin(self, doc, args):
        self.ask("POST", f"docs/{doc}/editing", {"ruleset": args.ruleset, "strategy": args.strategy, "model": args.model})

    def stored(self, doc):
        """The job's own file, which also has what the second look did not want."""
        try:
            return json.loads((self.folder / "data/editing" / doc / "progress.json").read_text(encoding="utf-8"))
        except FileNotFoundError:
            return None


def app(args):
    """Edits the passages, joined to one document for each language, for `--seconds`; the next run goes on."""
    folder = pathlib.Path(args.folder)
    program = App(folder)
    list_file = folder / "docs.json"
    if not list_file.exists():
        docs = []
        for which in ("clean", "flawed"):
            for lang in LANGUAGES:
                some = [p for p, w in tasks(args) if w == which and p["lang"] == lang]
                if some:
                    doc = program.document(lang, [t for p in some for t in p[which].split("\n\n")])
                    program.begin(doc, args)
                    docs.append({"doc": doc, "which": which, "passages": some, "job": None})
        list_file.write_text(json.dumps(docs))
    docs = json.loads(list_file.read_text())
    end = time.time() + args.seconds
    states, last = [], None
    # The piece in hand is waited for, or its time would be lost.
    where = lambda: [d["job"] and (d["job"]["round"], d["job"]["next"], d["job"]["state"] == "done") for d in docs]
    while states.count("done") + states.count("failed") < len(docs) and (time.time() < end or (last == where() and time.time() < end + 90)):
        time.sleep(0.5)
        states = [program.ask("GET", f"docs/{d['doc']}/editing?after=1000000")["state"] for d in docs]
        for d in docs:
            d["job"] = program.stored(d["doc"]) or d["job"]
        if time.time() < end:
            last = where()
    program.program.kill()
    list_file.write_text(json.dumps(docs))
    print(states, [(d["job"] or {}).get("next") for d in docs])
    # Back to passages.
    for name, extra in ((args.strategy, []), ("without-look", ["doubted"])):
        with open(f"{folder}-{name}.jsonl", "w", encoding="utf-8") as out:
            for d in docs:
                if not d["job"]:
                    continue
                job, block = d["job"], 0
                finished = job["state"] == "done" or not (folder / "data/editing" / d["doc"]).exists()
                read = len(job["texts"]) if finished else job["pieces"][job["next"]][0]["block"]
                words = sum(len(t.split()) for t in job["texts"][:read])
                for p in d["passages"]:
                    paragraphs = p[d["which"]].split("\n\n")
                    changes = []
                    for c in [c for key in ["changes"] + extra for c in job[key]]:
                        if block <= c["p"] < block + len(paragraphs):
                            before = sum(len(t) + 2 for t in paragraphs[: c["p"] - block])
                            text = paragraphs[c["p"] - block].encode()
                            start = before + len(text[: c["at"]].decode())
                            changes.append({"start": start, "end": start + len(c["old"]), "new": c["new"], "kind": c["kind"], "why": c["why"]})
                    block += len(paragraphs)
                    if block > read:
                        break
                    share = len(p[d["which"]].split()) / max(1, words)
                    out.write(json.dumps({"id": p["id"], "which": d["which"], "lang": p["lang"], "text": p[d["which"]], "mistakes": p["mistakes"],
                                          "changes": changes, "seconds": job["seconds"] * share}, ensure_ascii=False) + "\n")


# --- counting ---

def verdict(row, c):
    """"repair", "wrong repair" or "needless" """
    text = row["text"]
    if row["which"] == "flawed":
        for i, (s, e, right) in enumerate(row["mistakes"]):
            if c["start"] <= e and c["end"] >= s and not (c["end"] == s or c["start"] == e) or (c["start"], c["end"]) == (s, e):
                low, high = min(s, c["start"]), max(e, c["end"])
                got = text[low:c["start"]] + c["new"] + text[c["end"]:high]
                wanted = [text[low:s] + r + text[e:high] for r in right]
                return ("repair" if any(got.split() == w.split() for w in wanted) else "wrong repair"), i
    return "needless", None


def show(args):
    print("| Run | Found of the mistakes | Repairs | Wrong repairs | Needless, flawed text, per 1,000 words | Needless, clean text, per 1,000 words | Names or numbers | AI wording | s per 1,000 words |")
    print("|---|---|---|---|---|---|---|---|---|")
    for file in args.files:
        rows = [json.loads(l) for l in open(file, encoding="utf-8")]
        for row in rows:
            if args.margin is not None:
                row["changes"] = [c for c in row["changes"] if min(c["margins"]) > args.margin]
        found = mistakes = 0
        count = {"repair": 0, "wrong repair": 0, ("needless", "flawed"): 0, ("needless", "clean"): 0}
        words = {"flawed": 0, "clean": 0}
        facts = slop = seconds = 0
        listed = []
        for row in rows:
            words[row["which"]] += len(row["text"].split())
            seconds += row["seconds"] + (row.get("second", 0) if args.margin is not None else 0)
            hit = set()
            for c in row["changes"]:
                kind, which = verdict(row, c)
                count[kind if kind != "needless" else (kind, row["which"])] += 1
                old = row["text"][c["start"]:c["end"]]
                if kind == "repair":
                    hit.add(which)
                else:
                    facts += re.findall(r"\d+", old) != re.findall(r"\d+", c["new"])
                slop += any(w in c["new"].lower() and w not in row["text"].lower() for w in SLOP)
                listed.append((kind, row, c, old))
            if row["which"] == "flawed":
                mistakes += len(row["mistakes"])
                found += len(hit)
                listed += [("missed", row, {"start": s, "end": e, "new": "/".join(r), "why": ""}, row["text"][s:e])
                           for i, (s, e, r) in enumerate(row["mistakes"]) if i not in hit]
        per = lambda n, w: f"{n} = {1000 * n / w:.1f}" if w else "-"
        print(f"| {pathlib.Path(file).stem} | {found}/{mistakes} = {100 * found / max(1, mistakes):.0f} % | {count['repair']} | {count['wrong repair']} | "
              f"{per(count['needless', 'flawed'], words['flawed'])} | {per(count['needless', 'clean'], words['clean'])} | {facts} | {slop} | {1000 * seconds / max(1, sum(words.values())):.0f} |")
        if args.list:
            for kind, row, c, old in sorted(listed, key=lambda x: x[0]):
                around = row["text"][max(0, c["start"] - 30):c["start"]], row["text"][c["end"]:c["end"] + 25]
                margins = " ".join(f"{m:.1f}" for m in c.get("margins", []))
                print(f"  {kind:12} {row['id']:10} {row['which']:6} {margins:10} {around[0]}[{old} -> {c['new']}]{around[1]}  ({c['why']})".replace("\n", "/"))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="what", required=True)
    one = sub.add_parser("compare")
    one.add_argument("model")
    one.add_argument("file")
    one.add_argument("out")
    one.add_argument("--as", dest="form", default="list", choices=["list", "rewrite"])
    one.add_argument("--words", type=int, default=350)
    one.add_argument("--join", action="store_true", help="two English passages at once")
    one.add_argument("--part", help="1/4: every fourth passage, from the first")
    one.add_argument("--only", choices=["clean", "flawed"])
    one.add_argument("--lang", choices=LANGUAGES)
    one.add_argument("--look", choices=LOOKS)
    one = sub.add_parser("look")
    one.add_argument("model")
    one.add_argument("file")
    one.add_argument("out")
    one.add_argument("--look", choices=LOOKS, default="three")
    one = sub.add_parser("app")
    one.add_argument("model", help="its id in the catalog")
    one.add_argument("file")
    one.add_argument("folder", help="stays, and the next run goes on in it")
    one.add_argument("--strategy", default="careful")
    one.add_argument("--ruleset", default="proofreading")
    one.add_argument("--part")
    one.add_argument("--only", choices=["clean", "flawed"])
    one.add_argument("--lang", choices=LANGUAGES)
    one.add_argument("--seconds", type=int, default=75)
    one.set_defaults(join=False)
    one = sub.add_parser("show")
    one.add_argument("files", nargs="+")
    one.add_argument("--list", action="store_true")
    one.add_argument("--margin", type=float)
    args = parser.parse_args()
    {"compare": compare, "look": look_again, "app": app, "show": show}[args.what](args)


if __name__ == "__main__":
    main()
