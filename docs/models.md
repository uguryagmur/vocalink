# Choosing and adding AI models

For people and AI agents who change `src/models/catalog.rs`.

The app shows only what suits the user's language **and** computer, best first.
A model earns a place by being the best at something for someone: a language, a
memory size, names, speed. Otherwise leave it out: a short list is a feature.

**Facts.** Speech: the `transcribe_cpp` block in the model cards of
`huggingface.co/handy-computer` (FLEURS rates of the converted file). Assistant:
our own cases in `experiments/`; published scores only choose what to try. Bytes
and sha256: the `tree/main` API. Never from memory.

**Must hold:** free licence with commercial use; an architecture the bundled
`transcribe-cpp` / `llama-cpp-2` knows; thinking can be switched off. To be
recommended it was measured here. Its margins (`llm/src/decide.rs`) let it carry
out at most 1 in 100 of our story passages; then **new** cases, by someone who saw
no result, check them: the first such check found 7 of 107 where the old cases had
said none. In doubt words are written and the instruction is offered.

**Memory** (`models/fit.rs`): a model has `own` and `cached`. On a Mac both models
fit in the graphics share (2/3 of the memory, 3/4 above 36 GB). On the processor
speech + assistant hold at most half and, with file pages, at most 3/4 (good) or
85 % (tight). `from_gb` (Mac) and `from_gb_cpu` say from where one is recommended.

| Memory | Speech | Assistant |
|---|---|---|
| 8 GB | a light one of the language | Gemma 4 E2B |
| 16 GB and more | the best of the language | Gemma 4 E4B |
| from 32 GB without a graphics chip, 48 GB on a Mac | the same | Qwen4 35B |

**Bigger is not better by itself.** The catalog's order is the order of
recommendation. A bigger model goes first only when, on the same new cases
(`run.py compare`), it is at least 3 points better, carried out no more of the
story, and answers in about two seconds where it is recommended. Without a
graphics chip prefer mixture-of-experts models above 9B. A model nobody could try
says so in its `note`.

**Quantization.** Speech: `Q8_0` (Whisper large v3: `Q5_K_M`, for size); `Q4_K_M`
costs up to 0.6 points and is not faster. Assistant: `Q4_K_M` or a
quantization-aware / `UD-Q4_K_XL` file; below 4 bits only what our cases showed to
be good. KV cache: `F16`; `Q8` only for a cache over 500 MB after the same score,
never `Q4`. For sliding-window attention set `swa_full` to false.

**Context** (`models/context.rs`): 8192 tokens, 4096 where memory is short, up to
32768 by choice. A new context size needs `decide` to score the same.

**Steps:** the entry in `src/models/catalog.rs` with a comment naming the source
(for a language model also `growth`, speeds, `quality`); run
`experiments/assistant` or `vocalink transcribe` on a few sentences; numbers into
the experiment's RESULTS.md; `experiments/speech/check_catalog.py` (needs the
internet), `tests/site/models.py` (the website's list), `./test.sh`.
