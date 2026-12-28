#!/usr/bin/env python3
"""Loads each speech model the app would recommend and lets it write FLEURS
sentences in each language it is recommended for: word error rate (characters
for Chinese, Japanese and Korean), peak memory and speed.

    python3 experiments/speech/fetch_fleurs.py CACHE/fleurs
    python3 experiments/speech/measure.py CACHE [MODEL:LANG...]

CACHE/models holds the model files. Each result is kept in CACHE/results, so a
second run only does what is missing. Without MODEL:LANG the pairs are what the
program recommends on computers of 8 and of 16 GB."""

import json, os, re, subprocess, sys, tempfile, time, unicodedata, urllib.request, wave
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BINARY = ROOT / "target" / "release" / "vocalink"
BY_CHARACTER = {"ja", "ko", "zh"}
LOCK = "/tmp/vocalink-heavy.lock"


def recommended():
    """{(model, language)} as the program itself recommends them."""
    pairs = set()
    for gb in (8, 16):
        with tempfile.TemporaryDirectory() as tmp:
            server = subprocess.Popen(
                [BINARY, "--browser", "--no-open", "--port", "8899", "--data", tmp, "--models", tmp + "/models"],
                stdout=subprocess.PIPE, text=True, env={**os.environ, "VOCALINK_MEMORY_GB": str(gb), "HOME": tmp})
            try:
                key = server.stdout.readline().split("?k=")[1].split()[0]

                def get(path):
                    request = urllib.request.Request("http://localhost:8899" + path, headers={"Cookie": "vocalink-8899=" + key})
                    return json.load(urllib.request.urlopen(request, timeout=10))

                for language in get("/api/languages"):
                    code = language["code"]
                    pairs.add((get("/api/engines?lang=" + code)["recommended"]["speech"], code))
            finally:
                server.kill()
                server.wait()
    return pairs


def words(text, lang):
    text = unicodedata.normalize("NFKC", text).lower()
    if lang == "ar":  # vowel marks are optional in writing
        text = "".join(c for c in text if unicodedata.category(c) != "Mn")
    text = "".join(" " if unicodedata.category(c)[0] in "PS" else c for c in text)
    return list("".join(text.split())) if lang in BY_CHARACTER else text.split()


def distance(a, b):
    row = list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        last, row[0] = row[0], i
        for j, y in enumerate(b, 1):
            last, row[j] = row[j], min(row[j] + 1, row[j - 1] + 1, last + (x != y))
    return row[-1]


def run(cache, model, lang):
    said = json.loads((cache / "fleurs" / lang / "text.json").read_text())
    files = [str(cache / "fleurs" / lang / name) for name in said]
    with tempfile.TemporaryFile("w+") as out, tempfile.TemporaryFile("w+") as err:
        process = subprocess.Popen(
            ["flock", LOCK, BINARY, "transcribe", "--models", cache / "models", model, lang, *files],
            stdout=out, stderr=err)
        # flock waits for the program, so the largest of the two is the program's.
        peak = 0
        while process.poll() is None:
            peak = max(peak, high_water(process.pid))
            time.sleep(0.02)
        err.seek(0)
        out.seek(0)
        if process.returncode:
            return {"error": err.read().strip()[-500:]}
        lines = [line.rstrip("\n").split("\t") for line in out]
    errors = total = 0
    for path, _, text in lines:
        expected = words(said[Path(path).name], lang)
        errors += distance(expected, words(text, lang))
        total += len(expected)

    def seconds(path):
        with wave.open(path) as w:
            return w.getnframes() / w.getframerate()

    # The first file's time includes loading the model.
    timed = lines[1:]
    speed = sum(seconds(path) for path, *_ in timed) / (sum(int(ms) for _, ms, _ in timed) / 1000)
    return {
        "error_rate": round(100 * errors / total, 1), "memory": peak, "speed": round(speed, 1),
        "first_ms": int(lines[0][1]), "texts": [line[2] for line in lines],
    }


def high_water(pid):
    """VmHWM of the children of `pid`, in bytes."""
    try:
        children = Path(f"/proc/{pid}/task/{pid}/children").read_text().split()
        status = Path(f"/proc/{children[0]}/status").read_text()
        return int(re.search(r"VmHWM:\s+(\d+)", status)[1]) * 1024
    except (OSError, IndexError, TypeError):
        return 0


def main():
    cache = Path(sys.argv[1]).resolve()
    (cache / "results").mkdir(exist_ok=True)
    pairs = [tuple(a.split(":")) for a in sys.argv[2:]] or sorted(recommended())
    for model, lang in pairs:
        kept = cache / "results" / f"{model}_{lang}.json"
        if not kept.is_file():
            result = run(cache, model, lang)
            if "error" not in result:
                kept.write_text(json.dumps(result, ensure_ascii=False, indent=1))
        else:
            result = json.loads(kept.read_text())
        if "error" in result:
            print(f"{model} {lang} FAILED: {result['error']}", flush=True)
            continue
        print(f"{model:28} {lang}  errors {result['error_rate']:5.1f} %  "
              f"memory {result['memory'] / 1e9:4.2f} GB  speed {result['speed']:5.1f}x  "
              f"first {result['first_ms']} ms  | {result['texts'][0][:60]}", flush=True)


if __name__ == "__main__":
    main()
