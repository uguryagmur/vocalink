# AI Editing: measured results

Does the editor find mistakes, and does it leave good sentences alone? The second
question counts more. All on the owner's laptop, processor only, December 2026.

## The passages

41 passages of 130 to 280 words in `tune.txt` (20, everything could be looked at) and
`final.txt` (21, kept aside until the prompts and margins were set): English most, some
Turkish and German; prose out of copyright, articles, stories, dialogue, letters, e-mail.
153 mistakes were put in whose place and right form are known. The old prose was written
down from memory, not compared with a printed edition; models know it by heart. The other
passages and all mistakes are by the author of the editor, so they are his idea of a text.

## The last check, on the passages kept aside

With the real program, ruleset Proofreading (`run.py app`). `quick` is the same run with
the changes that the second look dropped: the first question is the same for both.

| Model, strategy | Mistakes found | Wrong repairs | Needless, clean text | Needless, text with mistakes |
|---|---|---|---|---|
| Gemma 4 E4B, `careful` | 9 of 17 | 0 | **0** in 3,900 words | 1 in 1,000 words |
| Gemma 4 E4B, `quick` | 9 of 17 | 0 | 2 in 3,900 words = 0.5 per 1,000 | 4 in 1,000 words |
| Qwen4 35B, `careful` | not measured | - | **0** in 1,150 words | - |
| Qwen4 35B, `quick` | not measured | - | 6 in 1,150 words = 5.2 per 1,000 | - |

No change to a name or a number, no typical AI wording, in any run.

**What this does not say.** Zero in 3,900 words still allows about 0.8 per 1,000 (95 %).
Only 17 of the 83 mistakes kept aside were reached in the time there was, all of them
English. `thorough` was tried with a stand-in for the model only. The rulesets
other than Proofreading, which may touch sentences that are correct, were not measured:
expect more needless changes from them.

Time with E4B: 21 s per 1,000 words of clean text, 129 s with 17 mistakes in 1,000 words.
**20,000 words** worked out from that: about 7 minutes when clean, about 43 when
full of mistakes. No text of that length was edited to the end.

## What each strategy may say about itself

- `quick`: "Shows everything it finds. Some of its changes are not needed."
- `careful`: "Drops what is no clear improvement. It misses some mistakes."
- `thorough`: "Takes about twice as long; we have not measured that it finds more."

## How it was chosen, on `tune.txt`

Small numbers: other work needed the computer as well. They show directions.

| Question | Runs (E4B unless named) | Chosen |
|---|---|---|
| A list of changes, or the piece written again? | One passage, with mistakes and clean. List 34 and 11 s, written again 35 and 29 s; the same mistakes found; clean text: 2 needless each | the list: a clean text costs a third, and each change has its reason |
| Pieces of 200 or 400 words? | The same three passages: 7 and 9 of 13 mistakes found; 103 and 92 s per 1,000 words | up to 350 words |
| A strict brief ("an unneeded change is worse than a missed mistake") or one that asks for every mistake? | The same three passages: strict 3 of 13 found, asking for all 7 of 13 | ask for all, and let the second look throw out |
| A second look without examples? | "Better" won in both orders for 3 of 10 repairs | no |
| A second look with 7 examples? | The new version ahead by 1.0 in both orders: 18 of 20 repairs stay, 2 of 5 needless changes go | yes, margin 1.0 |

Written again was compared with E4B only, and Qwen4 took part only in the first runs of the list: in
three passages it proposed nothing needless at all, but in the last check it did.
The margin was set with E4B and is used for every model.

## What is left

- Dialect in dialogue is sometimes corrected: "It were on the side" to "It was".
- Old punctuation is modernised when both looks agree: "universally acknowledged, that".
- A misspelled British word becomes the right American one when nothing else in the
  text tells the variant: "neighborhod" to "neighborhood".
- A slip is mended into the wrong tense when only the sentence before would tell:
  "now he stand" to "stands" in a story told in the past.
- The reason may name the wrong rule although the change is right.

## Again

    flock /tmp/vocalink-heavy.lock nice -n 15 python3 experiments/editing/run.py app gemma-4-e4b \
        experiments/editing/final.txt /tmp/final --seconds 100     # again until all are "done"
    python3 experiments/editing/run.py show /tmp/final-careful.jsonl /tmp/final-without-look.jsonl --list
