#!/usr/bin/env python3
"""Measures `decide` and `write` of vocalink-assistant.

    run.py decide MODEL.gguf cases_tune.tsv [--kv q8] [--margin M] [--sweep] [--show]
    run.py write MODEL.gguf write_cases.tsv
    run.py filter cases_tune.tsv cases_heldout.tsv      (no model)

Run whatever loads a model under `flock /tmp/vocalink-heavy.lock`.

A case is: language, what was heard, what is wanted, optionally the text before
the cursor. "-" is dictation. Otherwise calls separated by ";", each a tool name
with `key=value` arguments, "||" between answers that are equally right. A
target is unit:which[:count[:containing]], "/" separates allowed values, "*" is
anything not empty.
"""

import argparse
import json
import pathlib
import shlex
import statistics
import subprocess
import time

HERE = pathlib.Path(__file__).parent
HELPER = HERE.parent.parent / "target/release/vocalink-assistant"


def cases(files):
    for file in files:
        for line in pathlib.Path(file).read_text(encoding="utf-8").splitlines():
            if line and not line.startswith("#"):
                fields = line.split("\t")
                yield fields + [""] * (4 - len(fields))


def wanted(text):
    """The equally right answers, each a list of (tool, {key: value})."""
    if text == "-":
        return [[]]
    answers = []
    for answer in text.split(" || "):
        calls = []
        lex = shlex.shlex(answer, posix=True, punctuation_chars=";")
        lex.whitespace_split = True
        words = []
        for word in list(lex) + [";"]:
            if word != ";":
                words.append(word)
                continue
            calls.append((words[0], dict(w.split("=", 1) for w in words[1:])))
            words = []
        answers.append(calls)
    return answers


def same(want, got):
    if want == "*":
        return got not in (None, "")
    plain = lambda s: str(s).casefold().strip(" .,!?\"'“”„«»")
    return any(plain(w) == plain(got) for w in want.split("/"))


def same_target(want, got):
    if not isinstance(got, dict):
        return False
    unit, which, count, containing = (want.split(":") + ["", ""])[:4]
    if not same(unit, got.get("unit")):
        return False
    if containing:
        if containing.casefold() not in str(got.get("containing", "")).casefold():
            return False
    elif got.get("containing"):
        return False
    elif not same(which, got.get("which")):
        return False
    return got.get("which") == "all" or same(count or "1", got.get("count", 1))


def same_args(want, got):
    for key, value in want.items():
        check = same_target if key == "target" else same
        if key not in got or not check(value, got[key]):
            return False
    # An argument nobody asked for changes what happens, except these.
    harmless = lambda key: key == "edge" or (key == "count" and got[key] == 1)
    return all(key in want or harmless(key) for key in got)


def score(expected, calls):
    """(right decision, right tools, right arguments)"""
    answers = wanted(expected)
    decision = (not calls) == (answers == [[]])
    names = [c["tool"] for c in calls]
    same_names = [a for a in answers if [t for t, _ in a] == names]
    args = any(
        all(same_args(w, c["args"]) for (_, w), c in zip(a, calls)) for a in same_names
    )
    return decision, bool(same_names), args


class Helper:
    def __init__(self, model, kv, program):
        start = time.monotonic()
        self.child = subprocess.Popen(
            [program, model, "--kv", kv],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
        )
        hello = json.loads(self.child.stdout.readline())
        assert hello.get("ready"), hello
        self.start = time.monotonic() - start

    def ask(self, request):
        start = time.monotonic()
        self.child.stdin.write(json.dumps(request, ensure_ascii=False) + "\n")
        self.child.stdin.flush()
        reply = json.loads(self.child.stdout.readline())
        assert "error" not in reply, reply
        return reply, time.monotonic() - start

    def peak_mb(self):
        status = pathlib.Path(f"/proc/{self.child.pid}/status").read_text()
        line = next(l for l in status.splitlines() if l.startswith("VmHWM:"))
        return int(line.split()[1]) * 1024 // 1_000_000

    def close(self):
        self.child.stdin.close()
        self.child.wait()


def table(results):
    """results: [(language, is instruction, decision, tools, args)]"""
    groups = {}
    for lang, instruction, *right in results:
        for key in (lang, "all"):
            groups.setdefault((key, instruction), []).append(right)
    print("lang  instructions: decision tool args | story: kept as text")
    for lang in sorted({k for k, _ in groups}, key=lambda k: (k == "all", k)):
        yes = groups.get((lang, True), [])
        no = groups.get((lang, False), [])
        sums = [sum(r[i] for r in yes) for i in range(3)]
        print(
            f"{lang:4}  {sums[0]:3} {sums[1]:3} {sums[2]:3} /{len(yes):3}"
            f"  | {sum(r[0] for r in no):3}/{len(no):3}"
        )


def decide(args):
    tools = json.loads((HERE / "tools.json").read_text(encoding="utf-8"))
    helper = Helper(args.model, args.kv, args.helper)
    seconds, rows = [], []
    for lang, heard, expected, before in cases(args.files):
        request = {
            "op": "decide",
            "lang": lang,
            "utterance": heard,
            "tools": tools,
            "context": {"before": before},
        }
        if args.sweep:
            request["margin"] = -1000
        elif args.margin is not None:
            request["margin"] = args.margin
        reply, took = helper.ask(request)
        seconds.append(took)
        rows.append((lang, heard, expected, reply["calls"], reply["lead"]))
    peak = helper.peak_mb()
    helper.close()

    margins = [None]
    if args.sweep:
        margins = [-4, -2, -1, 0, 0.5, 1, 1.5, 2, 3, 4, 5, 6, 8]
    for margin in margins:
        results, wrong = [], []
        for lang, heard, expected, calls, lead in rows:
            if margin is not None and lead <= margin:
                calls = []
            right = score(expected, calls)
            results.append((lang, expected != "-", *right))
            if not (right[0] and right[2]):
                made = json.dumps(calls, ensure_ascii=False)
                kind = "STORY CARRIED OUT" if expected == "-" else "wrong"
                wrong.append(f"  {kind}: {lang} {heard}  =>  {made}  lead {lead:.1f}")
        taken = sum(1 for r in results if not r[1] and not r[2])
        missed = sum(1 for r in results if r[1] and not r[2])
        right = sum(1 for r in results if r[4] and r[2])
        if args.sweep:
            print(f"margin {margin}: story carried out {taken}, instructions missed "
                  f"{missed}, wholly right {right}/{len(results)}")
            continue
        if args.show:
            print("\n".join(wrong))
        table(results)
        print(f"wholly right {right}/{len(results)}, STORY CARRIED OUT {taken}, "
              f"instructions written as text {missed}")
    if args.sweep and args.show:
        for lang, heard, expected, calls, lead in rows:
            if expected == "-" or not score(expected, calls)[2]:
                print(f"  {lead:5.1f} {'story' if expected == '-' else 'WRONG'} {lang} "
                      f"{heard}  =>  {json.dumps(calls, ensure_ascii=False)}")
    rest = seconds[1:] or seconds
    print(
        f"start {helper.start:.1f} s, first passage {seconds[0]:.1f} s, then "
        f"{statistics.median(rest):.2f} s median, {statistics.mean(rest):.2f} s mean, "
        f"peak memory {peak} MB"
    )


def write(args):
    helper = Helper(args.model, args.kv, args.helper)
    for lang, instruction, text in (c[:3] for c in cases(args.files)):
        reply, took = helper.ask(
            {
                "op": "write",
                "lang": lang,
                "instruction": instruction,
                "text": text,
                "context": {},
            }
        )
        print(f"## {lang} {instruction}  ({took:.1f} s)\n   {text}\n-> {reply['text']}")
    print(f"peak memory {helper.peak_mb()} MB")
    helper.close()


# The test the page could make before it asks the model: a passage is sent only
# when it is short, or it has one of these word starts. Per language family.
LONG = 25
STEMS = {
    "en": "delet remov eras get_rid scratch chang replac rewrit write add compos make "
    "put turn center centre align move select go take jump undo redo read stop save "
    "open close start new switch find search how what who why where can could would "
    "will translat fix shorten cut bold italic underlin",
    "de": "lösch entfern streich mach schreib ersetz änder setz lies lese hör speicher "
    "öffne schließ füg verschieb markier formulier wie was wer",
    "es": "borr elimin quit deshaz haz pon escrib reescrib cambi léeme lee para guarda "
    "abre cierra mueve selecciona cuánt qué quién",
    "fr": "supprim efface annul mets met écri réécri remplac chang lis arrête "
    "enregistr ouvre ferme déplac sélectionn combien que qui",
    "tr": "sil kaldır yap yaz değiştir kısalt ekle al oku bırak durdur kapat kaydet aç "
    "geç ortala taşı seç git bul say kaç kim ne",
}


def might_be_instruction(lang, heard):
    words = [w.strip(".,!?;:\"'“”„«»¿¡") for w in heard.casefold().split()]
    if len(words) > LONG:
        return False
    stems = [s.replace("_", " ") for s in STEMS.get(lang, "").split()]
    joined = " " + " ".join(words)
    return any(f" {stem}" in joined for stem in stems)


def short_enough(lang, heard):
    return len(heard.split()) <= LONG


def prefilter(args):
    all_cases = list(cases([args.model, *args.files]))
    for name, test in (("at most %d words" % LONG, short_enough),
                       ("and a command word", might_be_instruction)):
        print(f"{name}: lang, instructions missed, story passages not sent")
        for lang in ["en", "de", "es", "fr", "tr"]:
            mine = [c for c in all_cases if c[0] == lang]
            yes = [c for c in mine if c[2] != "-"]
            no = [c for c in mine if c[2] == "-"]
            missed = [c[1] for c in yes if not test(lang, c[1])]
            spared = sum(1 for c in no if not test(lang, c[1]))
            print(f"  {lang}: {len(missed)}/{len(yes)}, {spared}/{len(no)}  {missed}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("what", choices=["decide", "write", "filter"])
    parser.add_argument("model")
    parser.add_argument("files", nargs="+")
    parser.add_argument("--helper", default=str(HELPER))
    parser.add_argument("--kv", default="f16", choices=["f16", "q8"])
    parser.add_argument("--margin", type=float)
    parser.add_argument("--sweep", action="store_true")
    parser.add_argument("--show", action="store_true")
    args = parser.parse_args()
    {"decide": decide, "write": write, "filter": prefilter}[args.what](args)


if __name__ == "__main__":
    main()
