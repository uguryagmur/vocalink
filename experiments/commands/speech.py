#!/usr/bin/env python3
"""What do speech models write when someone dictates a spoken command?

Synthesises the sentences below with espeak-ng and Piper voices and runs them
through the local speech models. Writes speech_outputs.tsv.

    python3 speech.py --voices data/tts --models <models dir> --vocalink target/release/vocalink
"""
import argparse, pathlib, subprocess

EN = [
    "begin quote it was a nightmare end quote",
    "She said, begin quote, I never want to see you again, end quote.",
    "open quote we are leaving at dawn close quote he whispered",
    "start quote nobody came end quote",
    "begin quote",
    "it was the worst night of my life end quote",
    "end quote",
    "close quote",
    "unquote",
    "He called it quote a minor setback unquote and left.",
    "single quote home end single quote",
    "open parenthesis she was lying close parenthesis",
    "open bracket sic close bracket",
    "When the rain stopped comma we went outside period",
    "Where are you going question mark",
    "Get out of my house exclamation mark",
    "Stop exclamation point",
    "There was only one thing left colon the letter period",
    "He waited semicolon she did not come period",
    "I wanted to tell him dash but I could not period",
    "a well hyphen known painter",
    "I thought you loved me dot dot dot",
    "I thought you loved me ellipsis",
    "The house was empty period new line He sat down period",
    "The end of summer period new paragraph Autumn came early period",
    "new paragraph",
    "new line",
    "scratch that",
    "delete that",
    "comma",
    "period",
    "full stop",
    "question mark",
    "I grew up in the Victorian period.",
    "He gave me a quote for the roof.",
    "She started a new line of work.",
    "The car came to a full stop.",
    "You missed a comma in the letter.",
    "He made a dash for the door.",
    "Her colon was inflamed.",
    "We begin quote work on Monday.",
    "I will not delete that photograph.",
]

TR = [
    "tırnak aç bu bir kabustu tırnak kapat",
    "Bana tırnak aç seni bir daha görmek istemiyorum tırnak kapat dedi.",
    "tırnak aç",
    "tırnak kapat",
    "Yağmur durunca virgül dışarı çıktık nokta",
    "Nereye gidiyorsun soru işareti",
    "Evimden çık ünlem işareti",
    "Geriye tek bir şey kalmıştı iki nokta mektup nokta",
    "Bekledi noktalı virgül o gelmedi nokta",
    "Beni sevdiğini sanmıştım üç nokta",
    "parantez aç yalan söylüyordu parantez kapat",
    "Ev boştu nokta yeni satır Oturdu nokta",
    "Yaz bitti nokta yeni paragraf Sonbahar erken geldi nokta",
    "yeni paragraf",
    "yeni satır",
    "bunu sil",
    "virgül",
    "nokta",
    "soru işareti",
    "Bu konuda son nokta henüz konmadı.",
    "Şirket yeni satır eklemeye karar verdi.",
    "Haritada iki nokta işaretlemişti.",
    "Lütfen bunu silme.",
]

VOICES = {
    "en": ["espeak", "en_US-lessac-medium", "en_GB-jenny_dioco-medium"],
    "tr": ["espeak", "tr_TR-dfki-medium"],
}
MODELS = {
    "whisper-large-v3-turbo": ["en", "tr"],
    "whisper-large-v3": ["en", "tr"],
    "qwen3-asr-1.7b": ["en", "tr"],
    "nemotron-3.5": ["en", "tr"],
    "cohere-transcribe-2.0": ["en"],
}


def synth(voices_dir, voice, lang, text, out):
    raw = out.with_suffix(".raw.wav")
    if voice == "espeak":
        subprocess.run(["espeak-ng", "-v", lang if lang == "tr" else "en-us", "-s", "150", "-w", raw, text], check=True)
    else:
        piper = voices_dir / "venv/bin/piper"
        subprocess.run([piper, "-m", voices_dir / f"{voice}.onnx", "-f", raw], input=text + "\n",
                       text=True, check=True, capture_output=True)
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-i", raw, "-ar", "16000", "-ac", "1",
                    "-af", "adelay=300,apad=pad_dur=0.4", out], check=True)
    raw.unlink()


def main():
    here = pathlib.Path(__file__).parent
    p = argparse.ArgumentParser()
    p.add_argument("--voices", type=pathlib.Path, required=True)
    p.add_argument("--models", required=True)
    p.add_argument("--vocalink", required=True)
    p.add_argument("--wav", type=pathlib.Path, default=pathlib.Path("data/tts/wav"))
    p.add_argument("--out", type=pathlib.Path, default=here / "speech_outputs.tsv")
    a = p.parse_args()
    a.wav.mkdir(parents=True, exist_ok=True)
    said = {}
    for lang, sentences in (("en", EN), ("tr", TR)):
        for voice in VOICES[lang]:
            for i, text in enumerate(sentences):
                out = a.wav / f"{lang}-{voice}-{i:02}.wav"
                if not out.exists():
                    synth(a.voices, voice, lang, text, out)
                said[str(out)] = (lang, voice, text)
    with open(a.out, "w") as f:
        f.write("model\tlang\tvoice\tsaid\theard\n")
        for model, langs in MODELS.items():
            for lang in langs:
                files = [k for k, v in said.items() if v[0] == lang]
                r = subprocess.run([a.vocalink, "transcribe", "--models", a.models, model, lang, *files],
                                   capture_output=True, text=True)
                if r.returncode:
                    print(model, lang, r.stderr[-500:])
                for line in r.stdout.splitlines():
                    path, _ms, heard = line.split("\t", 2)
                    _, voice, text = said[path]
                    f.write(f"{model}\t{lang}\t{voice}\t{text}\t{heard}\n")
                f.flush()
                print(model, lang, "done", flush=True)


if __name__ == "__main__":
    main()
