#!/usr/bin/env python3
"""Measures `decide` and `write` of vocalink-assistant.

    run.py decide MODEL.gguf tuning.tsv ... [--save OUT.jsonl] [--every 3] [--sample 110] [--margins FIRST,MAYBE,SURE] [--show] [--end]
    run.py show OUT.jsonl ... [--margins FIRST,MAYBE,SURE] [--show] [--by kind|lang]
    run.py sweep OUT.jsonl
    run.py compare A.jsonl B.jsonl
    run.py table OUT.jsonl ...
    run.py write MODEL.gguf write_cases.tsv

Run whatever loads a model under `flock /tmp/vocalink-heavy.lock nice -n 15`. A
watchdog stops the model before it takes the memory other programs need.

tools.json is made from ui/js/actions.js (`tests/ui/voice.py --write-tools`), and
which passages the page sends to the model at all (ui/js/voice/intent.js) is
checked against these cases by `tests/ui/voice.py filter`.

A case is: language, what was heard, what is wanted, optionally the text before
the cursor, after it, and selected ("\\n" is a new line; middle.tsv). " | " separates story and instructions said in one breath, in both.
A wish that is none of the tools is answered in two steps, as in the app: the first
chooses `other_command`, the second one of others.json (others_*.tsv has such cases).

"-" is story. Otherwise calls separated by ";", each a tool name with `key=value`
arguments, "||" between answers that are equally right. A target is
unit:which[:count[:containing]], "/" separates allowed values, "*" is anything not
empty, "*?" may also be missing. "# @name" starts a group of cases.
"""

import argparse
import collections
import json
import math
import pathlib
import random
import shlex
import statistics
import subprocess
import sys
import threading
import time

HERE = pathlib.Path(__file__).parent
HELPER = HERE.parent.parent / "target/release/vocalink-assistant"

# Half of the cases without a text of their own get this one: in the app there
# nearly always is some.
BEFORE = {
    "en": "The road bent twice before it reached the sea. Nobody had lived in the house since the fire.",
    "tr": "Yol denize varmadan önce iki kez kıvrılıyordu. Yangından beri evde kimse yaşamamıştı.",
    "de": "Die Straße machte zwei Bögen, bevor sie das Meer erreichte. Seit dem Brand wohnte niemand mehr im Haus.",
    "es": "El camino daba dos curvas antes de llegar al mar. Nadie había vivido en la casa desde el incendio.",
    "fr": "La route tournait deux fois avant d'atteindre la mer. Personne n'avait habité la maison depuis l'incendie.",
}


def cases(files):
    for file in files:
        for line in pathlib.Path(file).read_text(encoding="utf-8").splitlines():
            if line and not line.startswith("#"):
                fields = line.split("\t")
                yield fields + [""] * (4 - len(fields))


def grouped(files):
    """The cases with the name of their group."""
    number = 0
    for file in files:
        group = pathlib.Path(file).stem
        for line in pathlib.Path(file).read_text(encoding="utf-8").splitlines():
            if line.startswith("# @"):
                group = line[3:].strip()
            elif line and not line.startswith("#"):
                lang, heard, expected, *around = line.split("\t")
                before, after, selection = ([t.replace("\\n", "\n") for t in around] + [""] * 3)[:3]
                if not before and number % 2:
                    before = BEFORE.get(lang, "")
                number += 1
                yield {"group": group, "lang": lang, "heard": heard, "want": expected, "before": before,
                       "after": after, "selection": selection}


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
        if value.endswith("*?") or value == "*:*?":
            continue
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


def squeeze(text):
    return "".join(text.split())


def judge(case, parts, margins=None):
    """What became of the case: (story words carried out, story words offered as
    an instruction, [what became of each instruction])."""
    spans, at = [], 0
    for part in parts:
        calls = part.get("calls") or part.get("maybe") or []
        kind = "text" if not calls else "done" if "calls" in part else "offered"
        if margins and calls:
            _, maybe, sure = margins
            kind = "done" if part["score"] > sure else "offered" if part["score"] > maybe else "text"
        end = at + len(squeeze(part.get("heard") or part.get("text") or ""))
        spans.append((at, end, kind, calls))
        at = end
    said, wants = case["heard"].split(" | "), case["want"].split(" | ")
    assert len(said) == len(wants), case
    assert at == sum(len(squeeze(s)) for s in said), (case, parts)
    done = offered = False
    outcomes, start = [], 0
    for words, want in zip(said, wants):
        end = start + len(squeeze(words))
        touching = [s for s in spans if s[0] < end and s[1] > start and s[2] != "text"]
        if want == "-":
            done |= any(s[2] == "done" for s in touching)
            offered |= any(s[2] == "offered" for s in touching)
        elif not touching:
            outcomes.append("written")
        else:
            calls = [c for s in touching for c in s[3]]
            right = score(want, calls)[2]
            kind = "done" if all(s[2] == "done" for s in touching) else "offered"
            outcomes.append(kind + (" right" if right else " wrong"))
        start = end
    return done, offered, outcomes


def interval(k, n):
    """95 % interval of a share (Wilson)."""
    if not n:
        return "-"
    z, p = 1.96, k / n
    middle, half = p + z * z / (2 * n), z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n))
    low, high = (middle - half) / (1 + z * z / n), (middle + half) / (1 + z * z / n)
    return f"{100 * p:.0f} % ({100 * low:.0f}-{100 * high:.0f})"


def right(verdict):
    done, offered, outcomes = verdict
    return not done and not offered and all(o == "done right" for o in outcomes)


def report(rows, margins=None, show=False, by=None):
    groups = collections.defaultdict(list)
    for row in rows:
        verdict = judge(row, row["parts"], margins)
        groups["all"].append((row, verdict))
        if by:
            groups[row["group" if by == "kind" else by]].append((row, verdict))
        if show and not right(verdict):
            name = "STORY CARRIED OUT" if verdict[0] else "story offered" if verdict[1] else ", ".join(verdict[2])
            print(f"  {name}: {row['lang']} {row['heard']}  =>  {json.dumps(row['parts'], ensure_ascii=False)}")
    for name in sorted(groups, key=lambda n: (n == "all", n)):
        found = groups[name]
        story = [v for r, v in found if "-" in r["want"].split(" | ")]
        outcomes = [o for _, v in found for o in v[2]]
        count = collections.Counter(outcomes)
        n, good = len(outcomes), sum(right(v) for _, v in found)
        print(f"{name:18} wholly right {good}/{len(found)} = {interval(good, len(found))} | story passages {len(story)}: "
              f"CARRIED OUT {sum(v[0] for v in story)}, offered {sum(v[1] for v in story)} | instructions {n}: "
              f"done right {count['done right']} = {interval(count['done right'], n)}, offered right {count['offered right']}, "
              f"done wrong {count['done wrong']}, offered wrong {count['offered wrong']}, written {count['written']}")


def load(files):
    return [json.loads(line) for f in files for line in pathlib.Path(f).read_text(encoding="utf-8").splitlines()]


def sweep(rows):
    """What other margins would do, for rows measured with low ones."""
    for maybe in (-1, 0, 1, 2):
        for sure in (-1, 0, 1, 2, 3, 4, 4.5, 5, 6, 8):
            if sure < maybe:
                continue
            verdicts = [judge(r, r["parts"], (None, maybe, sure)) for r in rows]
            count = collections.Counter(o for v in verdicts for o in v[2])
            print(f"maybe {maybe:3} sure {sure:4}: story done {sum(v[0] for v in verdicts):2} offered {sum(v[1] for v in verdicts):3} | "
                  + ", ".join(f"{k} {count[k]}" for k in ("done right", "offered right", "done wrong", "offered wrong", "written")))


def table(files, margins=None):
    """The rows of RESULTS.md, for final2.tsv, with the given margins or those measured with."""
    print("| Run | Wholly right | Ordinary story carried out, offered | Story like an order carried out, offered "
          "| Instructions done right | offered right | done wrong | not noticed | Seconds (median, mean) |")
    print("|---|---|---|---|---|---|---|---|---|")
    for file in files:
        rows = load([file])
        found = [judge(r, r["parts"], margins) for r in rows]

        def story(*kinds):
            some = [v for r, v in zip(rows, found) if r["group"].split("-")[0] in kinds]
            return f"{sum(v[0] for v in some)}, {sum(v[1] for v in some)} of {len(some)}" if some else "-"

        count = collections.Counter(o for v in found for o in v[2])
        n, good, seconds = count.total(), sum(right(v) for v in found), [r["seconds"] for r in rows]
        print(f"| {pathlib.Path(file).stem} | {good}/{len(rows)} = {interval(good, len(rows))} | {story('plain')} | {story('hard', 'story')} "
              f"| {count['done right']}/{n} = {interval(count['done right'], n)} | {count['offered right']} | {count['done wrong']} | {count['written']} "
              f"| {statistics.median(seconds):.1f}, {statistics.mean(seconds):.1f} |")


def compare(a, b):
    """Whether two models differ on the same cases (sign test)."""
    a, b = ({(r["lang"], r["heard"]): right(judge(r, r["parts"])) for r in load([f])} for f in (a, b))
    both = a.keys() & b.keys()
    only_a = sum(a[k] and not b[k] for k in both)
    only_b = sum(b[k] and not a[k] for k in both)
    n = only_a + only_b
    p = min(1, 2 * sum(math.comb(n, i) for i in range(min(only_a, only_b) + 1)) / 2**n)
    print(f"{len(both)} cases; only the first right {only_a}, only the second {only_b}, p = {p:.3f}")


# What must stay free for everybody else, and the most a model may take for itself.
FREE, OWN = 3e9, 18e9


def memory(pid):
    """(memory only this process has, memory free for all), in bytes."""
    number = lambda path, key: next(int(l.split()[1]) * 1024 for l in open(path) if l.startswith(key))
    return number(f"/proc/{pid}/status", "RssAnon:"), number("/proc/meminfo", "MemAvailable:")


def watch(child, own=OWN, free=FREE, every=0.5):
    """Kills `child` when memory gets short, or when that cannot be told."""
    def loop():
        while child.poll() is None:
            try:
                mine, left = memory(child.pid)
                why = f"it holds {mine / 1e9:.1f} GB" if mine > own else f"only {left / 1e9:.1f} GB are free" if left < free else ""
            except (OSError, StopIteration, ValueError, IndexError) as e:
                why = f"memory cannot be read ({e!r})"
            if why and child.poll() is None:
                child.kill()
                print(f"WATCHDOG stopped the model: {why}", file=sys.stderr)
                return
            time.sleep(every)
    thread = threading.Thread(target=loop, daemon=True)
    thread.start()
    return thread


class Helper:
    def __init__(self, model, kv, program):
        start = time.monotonic()
        self.child = subprocess.Popen(
            ["ionice", "-c3", program, model, "--kv", kv],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
        )
        watch(self.child)
        hello = json.loads(self.child.stdout.readline())
        assert hello.get("ready"), hello
        self.start = time.monotonic() - start

    def ask(self, request):
        start = time.monotonic()
        self.child.stdin.write(json.dumps(request, ensure_ascii=False) + "\n")
        self.child.stdin.flush()
        reply = json.loads(self.child.stdout.readline())
        return reply, time.monotonic() - start

    def forget(self):
        """From now on count which memory is touched: a mapped model file that was only read while loading is not needed."""
        pathlib.Path(f"/proc/{self.child.pid}/clear_refs").write_text("1")

    def working(self):
        rollup = pathlib.Path(f"/proc/{self.child.pid}/smaps_rollup").read_text()
        return next(int(l.split()[1]) * 1024 / 1e9 for l in rollup.splitlines() if l.startswith("Referenced:"))

    def peak(self):
        status = pathlib.Path(f"/proc/{self.child.pid}/status").read_text()
        number = lambda key: next(int(l.split()[1]) * 1024 / 1e9 for l in status.splitlines() if l.startswith(key))
        return f"peak memory {number('VmHWM:'):.1f} GB, now {number('RssAnon:'):.1f} GB of its own, {self.working():.1f} GB used while answering"

    def close(self):
        self.child.stdin.close()
        self.child.wait()


# What the page says is open and chosen, for the second step.
STATE = "documents open: \"The house\", \"Notes\"; this one is rich text; text selected: no; theme=auto; zoom=1; focus=off; sidebar=on; rate=1"


def second_step(helper, rows):
    """Asks which of the other functions was meant, wherever the first step chose `other_command`. Returns how long each took."""
    tools, took = json.loads((HERE / "others.json").read_text(encoding="utf-8")), []
    for row in rows:
        for part in row["parts"]:
            key = "calls" if "calls" in part else "maybe"
            calls = part.get(key) or []
            if not any(c["tool"] == "other_command" for c in calls):
                continue
            found = []
            for call in calls:
                if call["tool"] == "other_command":
                    reply, seconds = helper.ask({"op": "decide", "other": True, "lang": row["lang"], "utterance": part.get("heard") or part["text"],
                                                 "what": call["args"]["what"], "state": STATE, "tools": tools})
                    assert "error" not in reply, (row, reply)
                    took.append(seconds)
                    found += reply["parts"][0]["calls"]
                else:
                    found.append(call)
            part.update({"first": calls, key: found})
    return took


def decide(args):
    tools = json.loads(pathlib.Path(args.tools).read_text(encoding="utf-8"))
    helper = Helper(args.model, args.kv, args.helper)
    _, first = helper.ask({"op": "prepare", "tools": tools})
    helper.forget()
    # What a stopped run has saved is not measured again.
    rows = load([args.save]) if args.save and pathlib.Path(args.save).is_file() else []
    out = open(args.save, "a", encoding="utf-8") if args.save else None
    done, began = {(r["lang"], r["heard"]) for r in rows}, time.monotonic()
    chosen = list(grouped(args.files))[:: args.every]
    if args.sample:
        # The same cases for every model, in the order of the file.
        chosen = [chosen[i] for i in sorted(random.Random(1).sample(range(len(chosen)), args.sample))]
    for case in chosen:
        if (case["lang"], case["heard"]) in done:
            continue
        if args.seconds and time.monotonic() - began > args.seconds:
            print(f"stopped after {len(rows)} of {len(chosen)} cases; the same command goes on")
            break
        if args.end:
            case.update(after="", selection="")
        # As `context()` in ui/js/voice/assistant.js. It also has the title and the
        # kind of the document, which are not part of the prompt.
        around = {key: case[key] for key in ("before", "after", "selection")}
        request = {"op": "decide", "lang": case["lang"], "utterance": case["heard"].replace(" | ", " "),
                   "tools": tools, "context": around, "sure": args.sure}
        if args.margins:
            request["margins"] = dict(zip(("first", "maybe", "sure"), args.margins))
        reply, took = helper.ask(request)
        assert "error" not in reply, (case, reply)
        if "parts" not in reply:
            # The helper of version 0.2 took a passage as a whole.
            words, lead = request["utterance"], reply["lead"]
            part = {"heard": words, "calls": reply["calls"], "score": lead} if reply["calls"] else {"text": words}
            reply = {"parts": [part], "leads": [lead], "scores": [lead]}
        if args.sure:
            reply.update(leads=[], scores=[])
        rows.append({**case, "parts": reply["parts"], "leads": reply["leads"], "scores": reply["scores"], "seconds": round(took, 2)})
        if out:
            out.write(json.dumps(rows[-1], ensure_ascii=False) + "\n")
            out.flush()
    asked = second_step(helper, rows)
    if out and asked:
        pathlib.Path(args.save).write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows), encoding="utf-8")
    peak = helper.peak()
    helper.close()
    if asked:
        print(f"second step {len(asked)} times: the first {asked[0]:.1f} s (it reads the list), then {statistics.median(asked[1:] or asked):.1f} s median")
    report(rows, show=args.show, by=args.by)
    seconds = [r["seconds"] for r in rows]
    print(f"start {helper.start:.1f} s, reading the tools {first:.1f} s, then {statistics.median(seconds):.2f} s median, "
          f"{statistics.mean(seconds):.2f} s mean, {sorted(seconds)[int(len(seconds) * 0.95)]:.1f} s for the slowest 5 %, {peak}")


def write(args):
    helper = Helper(args.model, args.kv, args.helper)
    helper.forget()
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
        assert "error" not in reply, reply
        print(f"## {lang} {instruction}  ({took:.1f} s)\n   {text}\n-> {reply['text']}")
    print(f"{helper.peak()}")
    helper.close()


def main():
    numbers = lambda text: [float(n) for n in text.split(",")]
    parser = argparse.ArgumentParser()
    parser.add_argument("what", choices=["decide", "show", "sweep", "compare", "table", "write"])
    parser.add_argument("files", nargs="+", help="for decide and write the model comes first")
    parser.add_argument("--helper", default=str(HELPER))
    parser.add_argument("--tools", default=str(HERE / "tools.json"))
    parser.add_argument("--kv", default="f16", choices=["f16", "q8"])
    parser.add_argument("--margins", type=numbers)
    parser.add_argument("--every", type=int, default=1, help="only every so many-th case")
    parser.add_argument("--sample", type=int, help="only so many cases, drawn at random")
    parser.add_argument("--seconds", type=int, help="stop after so long")
    parser.add_argument("--save", help="keep the answers here, and go on with what is there")
    parser.add_argument("--show", action="store_true")
    parser.add_argument("--sure", action="store_true", help="as if said with the instruction key held")
    parser.add_argument("--end", action="store_true", help="without what is after the cursor and selected")
    parser.add_argument("--by", choices=["kind", "lang"])
    args = parser.parse_args()
    if args.what in ("decide", "write"):
        args.model, *args.files = args.files
        {"decide": decide, "write": write}[args.what](args)
    elif args.what == "show":
        report(load(args.files), args.margins, args.show, args.by)
    elif args.what == "sweep":
        sweep(load(args.files))
    elif args.what == "table":
        table(args.files, args.margins)
    else:
        compare(*args.files)


if __name__ == "__main__":
    main()
