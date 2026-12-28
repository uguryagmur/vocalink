# Spoken instructions: measured results

"Remove the last three sentences" has to be done, "Remove the last three
sentences, said the editor" has to be written. Which model tells them apart, and
does it ask for the right thing?

Machine: Linux, AMD Ryzen AI 7 PRO 350, processor only, 8 threads. **Nothing was
measured on a Mac**: a graphics chip is several times faster.

`cases_tune.tsv` (112 cases) chose the prompt and the margins. `cases_heldout.tsv`
(95 cases: 48 instructions, 47 story sentences; English, Turkish, German, Spanish,
French) did not. "Right" is the right decision, the right tool and the right
arguments.

    flock /tmp/vocalink-heavy.lock python3 experiments/assistant/run.py decide MODEL.gguf \
        experiments/assistant/cases_heldout.tsv --show

| Model | Held-out right | Story carried out | Instructions written as text | Tuning right | First, then each | Peak memory |
|---|---|---|---|---|---|---|
| Qwen 3.5 2B Q4_K_M | 62/95 | 0 | 29 | 75/112 | 10 s, 0.5 s | 2.2 GB |
| Gemma 4 E2B QAT UD-Q4_K_XL | 61/95 | **2** | 29 | 76/112 | 14 s, 0.6 s | 4.3 GB |
| **Qwen 3.5 4B Q4_K_M** | 90/95 | 0 | 5 | 103/112 | 24 s, 1.4 s | 4.7 GB |
| the same, KV cache Q8 | 90/95 | 0 | 4 | 106/112 | 26 s, 1.5 s | 4.7 GB |
| **Qwen 3.5 9B Q4_K_M** | **94/95** | 0 | 1 | 110/112 | 41 s, 2.6 s | 9.1 GB |
| Gemma 4 26B A4B QAT UD-Q4_K_XL | 92/95 | 0 | 0 | 106/112 | 31 s, 2.2 s | 19.9 GB |

Times are means. "First" includes reading the tools once; the app does that when
dictation starts (`prepare`), so nobody waits for it at the first instruction.
Peak memory is the highest of the runs of a model.

## What follows from it

- **24 GB and more: the 9B.** It was the best of all, also better than the 26B
  that needs twice the memory. The 26B stays on offer as a further choice.
- **16 GB: the 4B.** Its mistakes are the harmless kind: an instruction is
  written down, and "scratch that" takes it back.
- **8 GB: the 2B**, which understands under half of the instructions. The fixed
  phrases of `ui/js/voice/phrases/` work without any model.
- **Gemma E2B is left out**: no better than the 2B, twice the memory, and it
  carried out two sentences of the story.
- **KV cache in 8 bits** saved 0.1 GB on the 4B and changed nothing else that is
  outside the noise: not worth it at this size, so the cache stays F16.
- Qwen4 35B A3B did not fit into this computer. It is on offer for 48 GB and
  more with the note that we have not tried it, and is never recommended first.

## The margin

A call has to be ahead of "no call" by a margin (`clearly` in
`llm/src/decide.rs`), chosen as the lowest that carried out no story sentence of
the tuning set: 0 for the 2B, 1.0 for the 4B and 9B, 5.2 for Gemma. With Gemma
26B one sentence of the tuning set stays at every margin ("Find me the captain."
searches for "the captain", which changes nothing in the text).

## Limits

95 cases are few: a difference of two or three is noise. They were written by
us, not collected from users. Languages other than these five were not measured.
