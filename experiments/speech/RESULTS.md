# Speech models: our own check

The error rates in `src/models/catalog.rs` are from the model cards of
`huggingface.co/handy-computer` (the whole FLEURS test set). This is the check
that each recommended model loads here, writes the language it is recommended
for, and needs the memory we say.

**Ten sentences per language**, so an error rate here can be off by several
points. It shows that a model works, not which one is better.

    python3 experiments/speech/fetch_fleurs.py CACHE/fleurs
    python3 experiments/speech/measure.py CACHE

Linux, AMD Ryzen AI 7 PRO 350, processor only, 8 threads. Errors are words, for
Chinese, Japanese and Korean characters. Speed 8x: a minute of speech takes 7.5 s.

| Model | Errors | Peak memory | Speed |
|---|---|---|---|
| Cohere Transcribe 2 | pl 1.7, ko 1.8, de 2.0, vi 2.0, pt 2.3, ja 2.7, el 3.3, en 3.3, fr 4.6, ar 5.1 | 2.8 GB | 7-9x |
| Cohere Transcribe 2 nano | it 1.7, ko 2.0, pt 3.8, vi 4.7, en 5.2, ja 6.1, el 9.1 | 0.8 GB | 14-30x |
| GigaAM multilingual v2 | ru 0.5, de 2.0, es 3.0, pl 3.4, ro 3.6, en 5.7, fr 5.9, nl 6.2 | 1.0 GB | 10-15x |
| Parakeet ultra | en 3.3, uk 4.7 | 1.2 GB | 24x |
| Canary 1B v2 | cs 6.9, en 7.1 | 2.1 GB | 14x |
| Whisper large v3 turbo | en 4.2, tr 9.1, sv 11.9 | 1.0 GB | 2x |
| Whisper large v3 | fi 3.9, en 5.2, tr 9.7, sv 12.5, no 12.7 | 1.6 GB | 2-3x |
| Qwen3-ASR 1.7B | en 2.8, id 5.7, zh 9.5, hi 14.2 | 2.8 GB | 2-5x |

Hindi, Swedish and Norwegian came out worse here than on the model cards (7.8,
7.8 and 8.2). Ten sentences cannot decide that; somebody who speaks the language
should try before we praise it.

## Files

`check_catalog.py` compares size and sha256 of every file in the catalog with
huggingface.co. Last run: all agree.
