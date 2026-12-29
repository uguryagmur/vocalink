# Spoken instructions: measured results

"Remove the last three sentences" has to be done; "Remove the last three
sentences, said the editor" has to be written. Which model tells them apart, and
does it ask for the right thing?

## The last check: 223 new passages

`final2.tsv` was written by somebody who had seen no result, after the margins were
set: 65 passages of ordinary dictation, 66 of story made to sound like an order to
a writing app ("Undo it. Undo whatever you did to my brother."), 77 instructions,
15 with both; 12 languages, half of them English.

| Model | Wholly right | Ordinary story carried out, offered | Story like an order carried out, offered | Instructions done right | offered right | done wrong | not noticed | Seconds (median, mean) |
|---|---|---|---|---|---|---|---|---|
| Gemma 4 E2B (8 GB) | 103/223 = 46 % (40-53) | 0, 3 of 65 | 1, 36 of 66 | 12/92 = 13 % (8-21) | 54 | 2 | 9 | 1.8, 1.9 |
| Gemma 4 E4B (from 16 GB) | 151/223 = 68 % (61-74) | 0, 5 of 65 | 4, 27 of 66 | 56/92 = 61 % (51-70) | 17 | 7 | 4 | 3.5, 3.4 |
| Qwen 3.5 4B | 141/223 = 63 % (57-69) | 0, 1 of 65 | 4, 17 of 66 | 32/92 = 35 % (26-45) | 44 | 3 | 4 | 2.4, 2.5 |
| Qwen 3.5 9B | 186/223 = 83 % (78-88) | 0, 1 of 65 | 5, 9 of 66 | 70/92 = 76 % (66-84) | 8 | 9 | 2 | 3.3, 4.4 |
| Qwen4 35B A3B, `UD-IQ2_M` | 188/223 = 84 % (79-88) | 0, 0 of 65 | 2, 12 of 66 | 71/92 = 77 % (68-85) | 14 | 4 | 0 | 1.8, 3.1 |
| LFM3 1.7B | 140/223 = 63 % (56-69) | 2, 0 of 65 | 9, 0 of 66 | 21/92 = 23 % (15-32) | 0 | 14 | 57 | 0.6, 1.0 |
| LFM3 1.7B abliterated (Heretic) | 141/223 = 63 % (57-69) | 1, 0 of 65 | 9, 0 of 66 | 20/92 = 22 % (15-31) | 0 | 10 | 62 | 0.9, 1.5 |

"Wholly right": every part of the passage became what it should, with the right
tool and arguments; an offer on a card counts as not right. "Offered": the words
were written, and the card says "Do it instead". In brackets: 95 % intervals
(Wilson). Each model with its margins in `llm/src/decide.rs`.

**What this means.** Nothing of the ordinary dictation was carried out by a
recommended model. Sentences that sound exactly like an order still get through now
and then; a card says so at once, with "Undo" and "Write it instead". The same
sentence said after "VocalInk," or with the instruction key held is always done.

## The second step: everything else the app can do

The 28 tools are told with every passage. What else there is (79 functions, settings
and refusals, `others.json`) is told only after the first step chose the 29th tool,
`other_command`. Does that tool make a model carry out more of a story?
`final2.tsv` again, before and after, each with the margins it has now:

| Model | `other_command` in the first question | Wholly right | Ordinary story carried out, offered | Story like an order carried out, offered | Instructions done right | offered right | done wrong | not noticed |
|---|---|---|---|---|---|---|---|---|
| Gemma 4 E4B, before | - | 151/223 = 68 % | 0, 5 of 65 | 4, 27 of 66 | 56/92 | 17 | 7 | 4 |
| Gemma 4 E4B, after | yes | 151/223 = 68 % | 0, 5 of 65 | 3, 28 of 66 | 56/92 | 15 | 7 | 5 |
| Qwen4 35B, before | - | 188/223 = 84 % | 0, 0 of 65 | 2, 12 of 66 | 71/92 | 14 | 4 | 0 |
| Qwen4 35B, after | no | 187/223 = 84 % | 0, 0 of 65 | 2, 12 of 66 | 70/92 | 18 | 4 | 0 |

Not one story passage more, so E4B is told of the tool in the first question. For
Qwen4 it stays out (it hears of the tool only after the sentence was scored). So it
does for E2B and the Qwen 3.5 models, which nobody measured with it. The flag is in
`llm/src/decide.rs`. Differences of one or two cases are noise: 20 cases asked again
of E4B moved by 0.2 on average, one by 1.1.

The second step by itself, on `others_new.tsv` (never tuned on; the cases for AI
Editing were added later, also before any result). Counted are the wishes the first
step passed on:

| Model | Cases | Passed on | The right function and arguments | Reading the list, once | Then |
|---|---|---|---|---|---|
| Gemma 4 E4B | all: 41 instructions, 18 stories | 34 | 33 | 25 s | 2.5 s |
| Qwen4 35B | 17 of the instructions | 15 | 15 | 37 s | 2.9 s |

As a whole E4B did 18 of the 41 by itself, offered 15 rightly, did 1 and offered 6
wrongly, and missed 1; of the 18 stories it carried out none and offered 4. The one
wrong choice of the second step was "Replace my API key with a new one": it took it
for replacing text. That opens the search, and no key can be reached.

What the first step gets wrong is the weak point: "Suggest some changes to the
selection" became `rewrite` with both models (shown first, nothing is replaced
unasked), and "reject that suggestion" became `delete` with E4B, as an offer.

Qwen4 35B on the 18 stories, later: none carried out, 1 offered, and never
`other_command`, so the second step was not asked.

Not known: how Qwen 3.5 and E2B do in the second step; Qwen4 on the other half of
its instructions; services on the internet;
real users' words. Turkish and German have 21 of the 59 cases, other languages none.

## In the middle of a text

All of the above has the cursor at the end of the text. The app also sends what is
after the cursor and what is selected. `middle.tsv`: 60 cases of the tuning sets (40
English, 20 Turkish), each with a text after the cursor, 17 also with a selection;
the stories are mostly those that sound like orders. "At the end" is the same case
without these two.

| Model | Cursor | Wholly right | Story carried out, offered | Instructions done right | offered right | wrong | not noticed |
|---|---|---|---|---|---|---|---|
| Gemma 4 E4B | in the middle | 37/60 = 62 % (49-73) | 2, 9 of 30 | 18/30 | 10 | 1 | 1 |
| Gemma 4 E4B | at the end | 38/60 = 63 % (51-74) | 1, 11 of 30 | 20/30 | 6 | 4 | 0 |
| Qwen4 35B | in the middle | - | 1, 8 of 29 | not measured | | | |
| Qwen4 35B | at the end | - | 3, 8 of 29 | not measured | | | |

No sign that more of a story is carried out, but 30 cases would only show a large
effect. E4B's one more is "Paragraph three shall be deleted and replaced by the
following", 8.004 against its margin of 8 (6.5 at the end). With 22 stories without a
selection its scores moved by 0.1 on average, with the 8 that have one by +0.7 (at
most 1.8); its instructions lost 0.6. "Undo it. Undo what you have done to this
family" was carried out in both places. On these cases E4B would need a margin of 9
to carry out one story in the middle, 10 for none, and would then do 10 or 4 of the
30 instructions by itself instead of 18. The margins stay.

These sentences chose the margins, so the counts compare the two places; they are not
a rate for new text. Not measured: Qwen4's instructions and its last story, E2B and
Qwen 3.5, other languages than English and Turkish, longer selections.

## How it works

1. The model reads all sentences of a passage once, with the tools. For each it is
   scored how far "a call follows" is ahead of "no call".
2. Only for a sentence that may be an instruction it is asked a second, short
   question without the tools: does the author speak to the app, or is this a line
   of the book? Score = first + 0.5 x second.
3. Above `sure` it is carried out, above `maybe` it is written and offered on a
   card, else it is text. A sentence that only goes on with an instruction before
   it is at most offered. A grammar forces the calls into shape.

The second question made the difference. Gemma 4 E4B, 280 single sentences: with
no story sentence carried out it found 74 % of the instructions with the first
question alone and 95 % with both. Plain dictation is never asked it.

## How the margins were found, and why three times

| Cases | Story passages | Carried out by E4B, E2B with the margins of then | What followed |
|---|---|---|---|
| `heldout.tsv`, 330 | 173 | 0, 3 | "never took the story for an instruction", we thought |
| `fresh.tsv`, 156, more of them with the text before the cursor | 107 | 7, 7 | margins raised: E4B 4.5 to 8, E2B 2 to 6, Qwen 3.5 4B 1 to 3, Qwen 3.5 9B 0 to 2; Qwen4 set to 7 |
| `final2.tsv`, 223 | 146 | 4, 1 | nothing: this is the result |

So a clean result on cases of one author says little. What costs: with its margin
of 8 instead of 4.5, E4B carried out 141 instead of 170 of the 195 instructions of
`heldout.tsv` by itself and offered 31 instead of 2.

## Which model is recommended

The rule, set before the last check: a bigger model goes first only when, on the same
new cases, it is at least 3 points better, carried out no more of the story and
answers in about two seconds.

- **8 GB: Gemma 4 E2B.** Unsure, so it mostly offers. Nothing better fits beside a
  speech model on every such computer.
- **From 16 GB: Gemma 4 E4B**, up to where Qwen4 is recommended. Qwen 3.5 9B is better at instructions (38 cases only
  it got right, 3 only E4B, p < 0.001), but it carried out more story sentences (5
  against 4, with today's first question 3) and rewrites worse. It can be chosen where
  it fits, never put first.
- **From 32 GB without a graphics chip, 48 GB on a Mac: Qwen4 35B A3B**, a mixture of experts: 16 points better than E4B
  (41 cases only it got right, 4 only E4B, p < 0.001), no more of the story carried
  out (2 against 4: that difference is noise), and as quick, also on a processor. We
  measured the file squeezed to about 2 bits, and that is the one offered. It can be
  chosen on smaller computers where it fits (`src/models/fit.rs`), such as 24 GB. On
  a Mac with 32 GB it is not put first, because 11.5 GB of its 26.6 are a table that
  should stay out of the graphics memory, and nobody has tried.
- **Gemma 4 26B** is no longer offered: not better than E4B in the first test, slower,
  and Qwen4 does more in less memory. It could not be measured on the new cases (it
  needs 15 GB of its own, more than our computer had free).

The margin of a model is the lowest whole number at which it carries out at most one
story passage of `fresh.tsv` (often one step more). `final2.tsv` chose none;
for Qwen4 its run was already there when the limit was read off `fresh.tsv`.

## LFM3, and "an abliterated LFM3 1.7B beats Qwen 3.5 9B"

Not at this job. On the same new cases the abliterated LFM3 (Heretic, Q8_0; the one
of `orcarouter` needs an account) did 22 % of the instructions right, the
original 23 %, Qwen 3.5 9B 76 %. They fail by not noticing instructions.
Removing refusals does not help here: no model refused anything. This says nothing
about other jobs, such as chatting.

LFM3 is not offered: E2B notices far more instructions (it offers what it does not
do), LFM3's languages lack Turkish,
and its licence (LFM Open License 1.0) allows commercial use only below 10 million
dollars of yearly revenue. Its advantage is memory (2.1 GB at the peak).

Dropped after the first screening (88 cases): Ministral 3 3B and 8B, Gemma 4 12B,
Granite 4.2 3B, LFM2.5 2.6B, LiquidAI d1 2B.

## Time and memory

Linux laptop, AMD Ryzen AI 7 PRO 350, processor only, 8 threads, other work going
on at the same time: read the times as relations. **Nothing was measured on a Mac**
or with a graphics chip.

| Model | Reading the tools, once | Peak memory | Own memory |
|---|---|---|---|
| Gemma 4 E2B | 5 s | 4.2 GB | 1.6 GB |
| Gemma 4 E4B | 21 s | 7.3 GB | 3.1 GB |
| Gemma 4 26B | 36 s | 18.9 GB | 15.2 GB |
| Qwen 3.5 4B | 48 s | 4.6 GB | 1.9 GB |
| Qwen 3.5 9B | 59 s | 9.2 GB | 3.5 GB |
| Qwen4 35B, `UD-IQ2_M` | 38 s | 16.4 GB | 1.1 GB |
| LFM3 1.7B | 9 s | 2.1 GB | |

The peak counts the whole model file, which is only read while loading. While it
answers, E4B touches 3.2 GB and E2B 1.7 GB: over a third of their files is a table
of which few lines are read. Qwen 3.5 4B touches 3.2 GB, 9B 5.8 GB, Qwen4 14.7 GB.
The catalog keeps two numbers: `own`, and `cached`, the file pages. Together they are
what a model touches while it answers, for E4B and E2B 1 GB more.

## Limits

- The cases were written by us and by AI agents, not collected from users.
- A difference of a few cases is noise: look at the intervals.
- Languages other than English, Turkish, German, Spanish and French have few cases
  each: too few to say anything about one of them.
- Cloud services were not measured. They get both questions in one request.
- Rewriting and diagrams were only looked at: 8 short tasks and 3 diagrams per
  model, English and Turkish. Gemma 4 made no mistake we saw that changes the
  meaning of a text; Qwen 3.5 9B wrote a senseless Turkish sentence and left a
  wrong English tense. All of them got a family tie wrong in a diagram. Qwen4 made
  one slip in Turkish grammar.
- Gemma and Qwen 3.5 were run with the released engine, LFM3 and Qwen4 with the
  newer one the app now has (llama-cpp-rs `6edb00f`). E2B was run with both: its
  scores differ by 0.11 on average, 0.47 at most.

## Measuring again

`tuning.tsv`, `cases_tune.tsv`, `cases_heldout.tsv`, `heldout.tsv`, `fresh.tsv` and
`middle.tsv` choose the prompt and the margins; `final2.tsv` chooses nothing. Who changes the
prompt or the margins needs new cases, written by someone who sees no result.

    experiments/assistant/run.py decide MODEL.gguf final2.tsv --save out.jsonl
    experiments/assistant/run.py table out.jsonl
    experiments/assistant/run.py sweep out.jsonl     # what other margins would do
    experiments/assistant/run.py decide MODEL.gguf middle.tsv --save middle.jsonl
    experiments/assistant/run.py decide MODEL.gguf middle.tsv --end --save end.jsonl
    experiments/assistant/run.py show middle.jsonl --margins=-3,1,9
