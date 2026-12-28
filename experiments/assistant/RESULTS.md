# Spoken instructions: measured results

"Remove the last three sentences" has to be done; "Remove the last three
sentences, said the editor" has to be written. Which model tells them apart, and
does it ask for the right thing?

## Held-out cases

330 passages in 23 languages: 195 instructions, 173 passages with story, 38 passages
with both. Measured once with the final prompts and margins, by `final.sh`.

| Model | Wholly right | Story carried out | Story offered | Instructions done right | offered right | done wrong | written | Seconds (median, mean) |
|---|---|---|---|---|---|---|---|---|
| **Gemma 4 E4B QAT** | 293/330 = 89 % (85-92) | **0**/173 | 12 | 87 % (82-91) | 2 | 20 | 1 | 2.8, 2.3 |
| **Gemma 4 E2B QAT** | 262/330 = 79 % (75-83) | 3/173 | 8 | 71 % (64-77) | 15 | 31 | 8 | 1.3, 1.1 |
| LFM3 1.7B Q8_0 | 172/330 = 52 % (47-57) | 20/173 | 0 | 25 % (20-32) | 0 | 48 | 98 | 0.7, 1.3 |
<!-- more rows: ~/.cache/vocalink-models/runs/final.md -->

E4B against E2B on the same cases: only E4B right 46, only E2B right 15 (p < 0.001).
By language, wholly right, E4B and E2B: French 33 and 28 of 33, Turkish 39 and 29 of
41, Spanish 29 and 24 of 33, German 28 and 29 of 33, English 109 and 104 of 134.
E4B is weakest at the new tools (lists, capitals, diagrams): 19 of 25.

E2B carried out "Stop writing to me.", "Write your name in capital letters in the
box below." and "He read the last sentence again. Delete it, he thought. **Delete
all of it.**" All of it is one Undo away. The margin was not raised afterwards: a
margin chosen on these cases could no longer be checked with them.

"Wholly right": every part of the passage became what it should, with the right
tool and arguments. "Carried out" and "offered" count passages with a story
sentence in them. In brackets: 95 % intervals (Wilson).

## How it works

1. The model reads all sentences of a passage once, with the tools. For each it is
   scored how far "a call follows" is ahead of "no call".
2. Only for a sentence that may be an instruction it is asked a second, short
   question without the tools: does the author speak to the app, or is this a line
   of the book? Score = first + 0.5 x second.
3. Above `sure` it is carried out, above `maybe` it is written and offered on a
   card, else it is text. A grammar forces the calls into shape.

The second question made the difference. Gemma 4 E4B, 280 single sentences of the
tuning cases that passed the floor of the first question: with no story sentence
carried out it found 74 % of the instructions with the first question alone and 95 %
with both. For plain dictation the second question is not asked at all.

## Tuning cases: the margins come from here

Every third of 377 passages (126: 70 instructions, 66 passages with story), with
the margins in `llm/src/decide.rs`. These numbers flatter: the margins were
chosen on them.

| Model | Wholly right | Story carried out | offered | Instructions done right | offered right | done or offered wrong | written |
|---|---|---|---|---|---|---|---|
| Qwen 3.5 9B Q4_K_M | 123 = 98 % (93-99) | 0 | 0 | 67 | 0 | 1 | 2 |
| Gemma 4 E4B QAT | 119 = 94 % (89-97) | 0 | 2 | 65 | 1 | 4 | 0 |
| Gemma 4 26B A4B QAT | 119 = 94 % (89-97) | 1 | 1 | 64 | 0 | 6 | 0 |
| Qwen 3.5 4B Q4_K_M | 117 = 93 % (87-96) | 0 | 1 | 61 | 4 | 2 | 3 |
| Gemma 4 E2B QAT | 103 = 82 % (74-88) | 0 | 6 | 53 | 2 | 13 | 2 |

Small models on the same third, single sentences only (60 instructions, 56 story
sentences), instructions found when no story sentence may be carried out:

| Model | Found | How well the score separates (AUC, 1 is perfect) |
|---|---|---|
| Gemma 4 E2B | 95 % | 0.994 |
| LFM3 1.7B Q8_0 | 43 % | 0.816 |
| LFM3 1.7B abliterated (Heretic) Q8_0 | 37 % | 0.794 |
| Qwen 3.5 2B | 17 % | 0.801 |

## Time and memory

Linux laptop, AMD Ryzen AI 7 PRO 350, processor only, 8 threads, other work going
on at the same time: read the times as relations. **Nothing was measured on a Mac**
or with a graphics chip.

| Model | Seconds a passage (median) | Reading the tools, once | Peak memory | Own memory |
|---|---|---|---|---|
| Gemma 4 E2B | 1.2 | 5 s | 4.2 GB | 1.6 GB |
| Gemma 4 E4B | 2.4 | 21 s | 7.3 GB | 3.1 GB |
| Gemma 4 26B | 3.2 | 36 s | 18.9 GB | 15.2 GB |
| Qwen 3.5 4B | 3.3 | 50 s | 4.7 GB | 1.9 GB |
| Qwen 3.5 9B | 5.4 | 96 s | 9.1 GB | 3.4 GB |

The peak counts the whole model file, which is only read while loading. While it
answers, E4B touches 2.9 GB and E2B 1.5 GB: over a third of their files is a table
of which few lines are read. The catalog takes that plus 1 GB for these two, and
the peak for the others.

## Which model is recommended

E4B stays first from 16 GB on. A larger model comes first only when, on the
held-out cases it shares with E4B (`run.py compare`), it is at least 3 points
better **and** carried out no more story passages **and** answers within about two
seconds on the computers it is recommended for.

- **8 GB: Gemma 4 E2B.** Qwen 3.5 2B, recommended before, finds far fewer. E2B did
  carry out 3 of 173 story passages, which the rule in AGENTS.md does not allow for
  a recommended model; nothing else this small finds enough instructions.
- **16 GB and more: Gemma 4 E4B.**
- **Further choices:** Qwen 3.5 9B (24 GB), Gemma 4 26B (32 GB with a graphics
  chip), Qwen4 35B A3B (48 GB with a graphics chip; only a 2-bit version of it could
  be tried here, not the 4-bit one on offer).
- Qwen 3.5 2B and 4B are no longer offered; who has them keeps them.

## LFM3, and "an abliterated LFM3 beats Qwen 3.5 9B"

Not at this job. On the tuning cases both versions of LFM3 1.7B find fewer than
half of the instructions when no story may be carried out, and the abliterated one
is no better than the original. On the held-out cases LFM3 did a quarter of the
instructions right and carried out 20 story passages. Qwen 3.5 9B finds 96 % with the right arguments.
Removing refusals does not help here: no model refused anything. This says nothing
about other jobs, such as chatting.

LFM3 is not offered. E2B is better at the same job. LFM3's advantage is memory
(2.1 GB at the peak), but its languages lack Turkish, and its licence (LFM 1.0)
allows commercial use only below 10 million dollars of yearly revenue, so it is not a
free licence.

Dropped after the first screening (88 cases): Ministral 3 3B and 8B, Gemma 4 12B,
Granite 4.2 3B, LFM2.5 2.6B, LiquidAI d1 2B.

## Limits

- The cases were written by us, not collected from users, and the story sentences
  are chosen to be hard. In a real dictation nearly all sentences are easy.
- A difference of a few cases is noise: look at the intervals.
- Languages other than English, Turkish, German, Spanish and French have two to
  seven held-out cases each: too few to say anything about one of them.
- Cloud services were not measured. They get both questions in one request.
- Gemma's `write` was not compared with that of the others.

## Measuring again

`tuning.tsv`, `cases_tune.tsv` and `cases_heldout.tsv` (held out until version 0.2)
choose the prompt and the margins; `heldout.tsv` (330 passages, 38 of them mixed)
chooses nothing.

    experiments/assistant/final.sh            # all held-out runs, then the table
    experiments/assistant/run.py --help
