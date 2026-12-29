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

## After showing the model the other commands as marks

Three changes brought the recall back; the numbers of the section above are
"before".

1. **Context** (`src/commands.rs`). The model used to see the other commands of
   the passage as raw words, and a sentence full of them reads as nonsense. Now
   earlier decisions, and later commands that do not look like prose, are already
   typed as marks in the text around the phrase.
2. **A break after a mark** (`src/commands.rs`). "new line" or "new paragraph"
   right after a mark that was accepted is applied without a question.
3. **Prompt** (`llm/src/main.rs`). Four more examples per language (a full stop
   before a line break, a long sentence ending in a full stop, two nouns), and
   "yes" must beat "no" by 0.35, because a lost story word is worse than a
   command left as words. The prompt grew, so the context is 2048 tokens.

The prompt and the margin were chosen on `cases_tune.tsv` and
`cases_tune_text.tsv` (35 whole passages). `cases_fresh.tsv` (45 dictated, 56
story passages) was written before any change and not used to choose anything,
but its "before" errors had been seen. A passage counts only if the whole text is
exactly as wanted. One further prompt sentence was tried and dropped: 43/46 on
the tuning set instead of 45/46.

| Before -> after | rules alone | with 2B | with 4B |
|---|---|---|---|
| **Fresh: dictated passages right, 45** | 2 -> 2 | 7 (before not measured) | **15 -> 40** |
| **Fresh: story passages untouched, 56** | 56 -> 56 | 56 (before not measured) | **50 -> 56** |
| Real speech output: commands, 647 | 370 -> 370 | 371 -> 383 | **394 -> 441** |
| ... heard right, 414 | 325 -> 325 | 326 -> 338 | 345 -> 392 |
| Real speech output: prose, 167 | 126 -> 126 | 126 -> 126 | 126 -> 126 |
| Tune: commands applied, 21 | 3 -> 3 | 12 -> 13 | 21 -> 20 |
| Held-out: commands applied, 37 | 5 -> 5 | 23 -> 22 | 36 -> 35 |
| Tune: story words removed, 25 | 0 -> 0 | 1 -> 1 | 2 -> 0 |
| Held-out: story words removed, 46 | 0 -> 0 | 0 -> 0 | 2 -> 2 |
| Review: story words removed, 16 | 0 -> 0 | 0 -> 0 | 1 -> 0 |

Speed on a busy computer, 4 threads: 4B 1.14-1.19 s per question (about the same
before the change), 2B 0.44-0.48 s. Peak memory: 4B 4.3 GB, 2B 2.0 GB. Starting
takes longer (4B 28 s, before 19-20 s) because the fixed prompt is longer. A
sentence with several commands needs several questions.

## What still fails

- Without a model, a command with no pause around it stays a word: "we went
  outside period", "Yağmur durunca virgül dışarı çıktık nokta". The 2B also
  leaves most of these as words.
- With the 4B, some dictated sentences still keep their command words: "There was
  only one thing left colon the letter period", "Bekledi noktalı virgül o gelmedi
  nokta", a sentence that has a story "period" and dictated ones, and "hyphen"
  between two words. One refused command makes the next ones harder.
- The 4B still turns two Turkish story phrases of the held-out set into marks:
  "İki şehir arasında iki nokta işaretledim", "Raporda üç nokta dikkatimi çekti".
- About a third of the real speech commands were misheard by the speech model;
  most of the remaining errors are there.
- A story sentence that stands as its own utterance, "No. Period.", reads as a
  command.
- "open quotes" and "close quotes" both in one passage of story count as a pair.

## Run again

The programs of that time are gone: `src/commands.rs` is `src/speech/commands.rs` now, and
`vocalink-judge` became the `judge` question of `vocalink-assistant`. As it was run:

    rustc --edition 2021 -O experiments/commands/eval.rs -o data/eval
    data/eval judge experiments/commands/cases_heldout.tsv target/release/vocalink-judge MODEL.gguf
    data/eval judge experiments/commands/cases_review.tsv target/release/vocalink-judge MODEL.gguf
    data/eval replay experiments/commands/speech_outputs.tsv target/release/vocalink-judge MODEL.gguf > out.txt
    python3 experiments/commands/score.py out.txt
    data/eval text experiments/commands/cases_fresh.tsv target/release/vocalink-judge MODEL.gguf

Several files, separated by commas, share one start of the model. `EVAL_CACHE=FILE`
keeps the answers for the next run; use a new file for each judge build and model.
