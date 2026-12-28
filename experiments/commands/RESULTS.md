# Spoken commands: measured results

Machine: Linux x86_64, AMD Ryzen AI 7 PRO 350, 16 threads, CPU only, 8 threads
used. **Nothing was measured on a Mac**: speed and memory there (GPU) will differ.

## Deciding doubtful phrases

`cases_tune.tsv` (46 cases) was used to choose the prompt. `cases_heldout.tsv`
(83 cases) was not. Each case is one phrase: command or part of the story.
Where the rules do not ask the model, their own decision counts.

| Judge | File (bytes) | Tune /46 | Held-out /83 | Held-out: story kept /46 | Held-out: command applied /37 | s per question | Peak memory |
|---|---|---|---|---|---|---|---|
| rules alone | - | 40 (87%) | 63 (76%) | 35 | 28 | - | - |
| Qwen3.5 0.8B Q8_0 | 811,843,840 | 34 (74%) | 65 (78%) | 29 | 36 | 0.15-0.17 | 1.0 GB |
| Qwen3.5 2B Q4_K_M | 1,280,835,840 | 40 (87%) | 73 (88%) | 45 | 28 | 0.31-0.35 | 1.9 GB |
| Granite 4.2 3B Q4_K_M | 2,244,011,552 | 40 (87%) | 74 (89%) | 45 | 29 | 0.73-0.82 | 3.8 GB |
| Gemma 4 E2B QAT UD-Q4_K_XL | 2,620,370,976 | 39 (85%) | 77 (93%) | 42 | 35 | 0.41-0.47 | 3.9 GB |
| **Qwen3.5 4B Q4_K_M** (default) | 2,740,937,888 | 44 (96%) | **79 (95%)** | 43 | 36 | 0.78-0.84 | 4.3 GB |
| Qwen3.5 9B Q4_K_M (larger) | 5,680,522,464 | 46 (100%) | 80 (96%) | 45 | 35 | 1.4-1.6 | 8.4 GB |

All are Apache 2.0 (as tagged on huggingface.co). Peak memory is the process's
peak resident size (`VmHWM`), which includes the mapped model file.

- **Default: Qwen3.5 4B.** The only model up to 4 GB that is clearly better than
  the rules on both sets.
- **Lighter: Qwen3.5 2B.** Much better than the rules on the held-out set, only
  equal on the tuning set.
- **For 32 GB: Qwen3.5 9B.** Only a little better (3 more of 129 cases), about
  twice as slow and large.
- Speech models measured through `vocalink transcribe` peak at 1.0 GB (Whisper
  large v3 turbo), 2.4 GB (Cohere) and 2.6 GB (Qwen3-ASR). With the 4B that is
  5.3-6.9 GB, inside the 6-8 GB budget.

## Prompt

One design: the model sees what was said and how it would be typed, and answers
yes or no (the two scores are compared). Five question forms were tried on the
tuning set only, with several models. With Qwen3.5 4B the old "is the bracketed
phrase the command?" scored 39/46 and the chosen form 45/46 (44/46 after its
instructions were reworded to match what the model now sees).

The model reads the fixed start of the prompt once and its state is restored for
each question. This took the 2B from 2.98 s to 0.34 s per question.

## End to end, on real speech model output

`speech_outputs.tsv`: 814 sentences from synthetic voices through five speech
models. `score.py` counts a sentence as right when the text is what was meant
(capitals and a final full stop ignored). "Heard right": the speech model wrote
every spoken word, so a wrong result is ours.

| Judge | Commands, all | Commands, heard right | Prose, all | Prose, heard right |
|---|---|---|---|---|
| rules alone | 442/647 (68%) | 394/414 (95%) | 123/167 | 123/127 |
| with 2B | 434/647 (67%) | 386/414 (93%) | 126/167 | 126/127 |
| with 4B | 435/647 (67%) | 386/414 (93%) | 126/167 | 126/127 |

(Not run with the 9B.) Most wrong results are the speech model's: a command
misheard ("Karma" for comma, "the lips, sis" for ellipsis, Turkish commands in
synthetic voices above all).

**On this material the model does not beat the rules.** It is nearly all dictated
commands, where the rules are already right; the model helps with story text that
contains command words (the case sets above), and costs a few commands.

Before this was fixed, rules with the 4B got only 372/647: the model said "no"
to a "period." that ended a sentence. Now an ordinary word is not asked about
when a pause or the end of the passage follows it, or a sure command does; and a
"hyphen" the speech model already wrote as a compound is applied.

## After the text-safety change (never drop a doubtful word)

A word is now removed only on strong evidence (the speech model's punctuation,
or both halves of a pair); otherwise the model is asked, and without one the
words stay. The tables above this section were measured **before** that change.
`cases_review.tsv` (16 cases, all story: sentences a review found altered) was
added; it was not used to choose the prompt. The prompt was not changed.

(a) dictated commands applied (more is better) and (b) story words wrongly
removed (less is better), before -> after:

| Cases | rules alone | with 2B | with 4B |
|---|---|---|---|
| (a) tune, 21 commands | 19 -> 3 | 16 -> 12 | 21 -> 21 |
| (a) held-out, 37 commands | 30 -> 5 | 28 -> 23 | 36 -> 36 |
| (b) tune, 25 story | 4 -> 0 | 1 -> 1 | 2 -> 2 |
| (b) held-out, 46 story | 11 -> 0 | 1 -> 0 | 3 -> 2 |
| (b) review, 16 story | 16 -> 0 | 12 -> 0 | 12 -> 1 |
| Real speech output: commands, 647 | 442 -> 370 | 434 -> 371 | 435 -> 394 |
| ... heard right, 414 | 394 -> 325 | 386 -> 326 | 386 -> 345 |
| Real speech output: prose, 167 | 123 -> 126 | 126 -> 126 | 126 -> 126 |

The case files mostly write commands with no punctuation around them, so the
rules alone now leave nearly all of those as words. Speed and memory are as above.

## What still fails

- Without a model, a command with no pause around it stays a word: "we went
  outside period", "Yağmur durunca virgül dışarı çıktık nokta", "the night was
  long new paragraph the morning came".
- With the 4B (the default), real speech output still loses commands that read
  like prose ("the letter period", "came early period", "summer period new
  paragraph") and Turkish mid-sentence "virgül" or "iki nokta".
- The 4B turns "The store will open parentheses." into a bracket.
- A story sentence that stands as its own utterance, "No. Period.", reads as a
  command.
- "open quotes" and "close quotes" both in one passage of story count as a pair.

## Run again

    rustc --edition 2021 -O experiments/commands/eval.rs -o data/eval
    data/eval judge experiments/commands/cases_heldout.tsv target/release/vocalink-judge MODEL.gguf
    data/eval judge experiments/commands/cases_review.tsv target/release/vocalink-judge MODEL.gguf
    data/eval replay experiments/commands/speech_outputs.tsv target/release/vocalink-judge MODEL.gguf > out.txt
    python3 experiments/commands/score.py out.txt
