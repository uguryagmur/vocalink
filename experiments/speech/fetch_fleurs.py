#!/usr/bin/env python3
"""The first sentences of the FLEURS test set (google/fleurs on Hugging Face,
CC-BY-4.0) for every language of the app: WAV files and what is said in them.
The archive is read only as far as needed.

    python3 experiments/speech/fetch_fleurs.py DIR"""

import csv, io, json, sys, tarfile, urllib.request, wave
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

CONFIGS = {
    "en": "en_us", "es": "es_419", "fr": "fr_fr", "de": "de_de", "it": "it_it", "pt": "pt_br",
    "nl": "nl_nl", "pl": "pl_pl", "ru": "ru_ru", "uk": "uk_ua", "tr": "tr_tr", "ar": "ar_eg",
    "hi": "hi_in", "ja": "ja_jp", "ko": "ko_kr", "zh": "cmn_hans_cn", "vi": "vi_vn", "el": "el_gr",
    "sv": "sv_se", "no": "nb_no", "fi": "fi_fi", "cs": "cs_cz", "ro": "ro_ro", "id": "id_id",
}
BASE = "https://huggingface.co/datasets/google/fleurs/resolve/main/data/"
COUNT = 10


def fetch(out, lang, config):
    folder = out / lang
    if (folder / "text.json").is_file():
        return lang
    folder.mkdir(parents=True, exist_ok=True)
    table = urllib.request.urlopen(BASE + config + "/test.tsv", timeout=60).read().decode()
    said = {row[1]: row[2] for row in csv.reader(io.StringIO(table), delimiter="\t", quoting=csv.QUOTE_NONE)}
    texts = {}
    with urllib.request.urlopen(BASE + config + "/audio/test.tar.gz", timeout=60) as stream:
        with tarfile.open(fileobj=stream, mode="r|gz") as tar:
            for member in tar:
                name = Path(member.name).name
                if not member.isfile() or name not in said:
                    continue
                (folder / name).write_bytes(to_int16(tar.extractfile(member).read()))
                texts[name] = said[name]
                if len(texts) == COUNT:
                    break
    (folder / "text.json").write_text(json.dumps(texts, ensure_ascii=False, indent=1))
    return lang


def to_int16(data):
    """FLEURS has 32-bit float WAV files, which Python's `wave` cannot read."""
    import array, struct

    at, samples, kind = 12, None, None
    while at + 8 <= len(data):
        tag, size = data[at : at + 4], struct.unpack("<I", data[at + 4 : at + 8])[0]
        if tag == b"fmt ":
            kind, channels, rate = struct.unpack("<HHI", data[at + 8 : at + 16])
            assert channels == 1 and rate == 16000, (channels, rate)
        elif tag == b"data":
            samples = data[at + 8 : at + 8 + size]
        at += 8 + size + size % 2
    if kind == 1:
        return data
    assert kind == 3, kind
    floats = array.array("f", samples)
    out = io.BytesIO()
    with wave.open(out, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(16000)
        w.writeframes(array.array("h", (max(-32768, min(32767, round(x * 32767))) for x in floats)).tobytes())
    return out.getvalue()


if __name__ == "__main__":
    out = Path(sys.argv[1])
    with ThreadPoolExecutor(8) as pool:
        for lang in pool.map(lambda item: fetch(out, *item), CONFIGS.items()):
            print("have", lang, flush=True)
