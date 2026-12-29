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
`story.txt` (one story, 1,933 words, 38 mistakes) and `clumsy.txt` (correct but clumsy) came later.

## How good it is

With the real program (`run.py app`, `long.py`), 8,192 tokens of context. "Needless" counts every
change that mends none of the known mistakes, "wrong" one at a mistake that does not give the right
form. The code changed between the runs (below), so no row is a clean test of the last version.

### Proofreading, texts with mistakes

| Model, strategy | Texts | Words | Found | Wrong | Needless |
|---|---|---|---|---|---|
| Qwen4 35B, `careful` | final.txt: 2 English, 2 Turkish, 2 German passages | 1,009 | 18 of 24 (English 6 of 6, Turkish 6 of 9, German 6 of 9) | 1 | 0 |
| Qwen4 35B, `quick` | its English part | 403 | 6 of 6 | 0 | 0 |
| Gemma 4 E4B, `careful` | final.txt: 2 English passages | 403 | 3 of 6 | 0 | 0 |
| Gemma 4 E4B, `careful` | story.txt and 13 passages of tune.txt (the long run) | 4,705 | 38 of 85 | 4 | 6 = 1.3 per 1,000 |
| Gemma 4 E4B, `quick` | the same | 4,705 | 41 of 85 | 6 | 13 = 2.8 per 1,000 |
| Gemma 4 E4B, `thorough` | the first 4 passages of story.txt | 949 | 6 of 19 | 0 | 0 |
| Gemma 4 E4B, `careful` | the same 4 passages | 949 | 7 of 19 | 1 | 1 |

`quick` is the `careful` run with what the second look dropped. `thorough` was stopped in its last
round, which had looked at one of its pieces again; with 19 mistakes, 6 and 7 are the same.
Of the 83 mistakes of final.txt, Qwen4 was asked about 24 and E4B about 6 in this round.

### Clean texts, Proofreading: measured in the round before, with 4,096 tokens and the older checks

| Model, strategy | Words | Needless |
|---|---|---|
| Gemma 4 E4B, `careful` / `quick` | 3,900 | 0 / 2 = 0.5 per 1,000 |
| Qwen4 35B, `careful` / `quick` | 1,150 | 0 / 6 = 5.2 per 1,000 |

### The other rulesets, `careful`, clean English passages of tune.txt, every change read

| Ruleset, model | Words | Changes | Better | Needless | Worse |
|---|---|---|---|---|---|
| Fiction, Qwen4 35B | 712 | 0 | - | - | - |
| Article as it was, Qwen4 35B | 233 | 1 | 0 | 0 | 1 |
| Article as it was, E4B | 1,142 | 2 | 0 | 0 | 2 |
| Article with a stricter second look (margin 2.5), E4B | 2,769 | 1 | 0 | 1 | 0 |
| **Article as it is now, E4B** | 2,160 | 0 | - | - | - |
| Article as it is now, E4B, on correct but clumsy text (clumsy.txt) | 280 | 3 | 3 | 0 | 0 |

Not measured: Fiction with E4B, Article as it is now with Qwen4, and Non-fiction, Letters and Plain
language with any model.
The margin of the second look for style was chosen on 25 changes, 16 of them from clumsy.txt: the
last row is where it was tuned, not a check of it.

### A long text

E4B, `careful`, the 8,423 words of `long.py`: **not edited to the end.** 4,747 words took 590 s of
the model (124 s per 1,000 words, 18 mistakes in 1,000), 600 s in all with seven starts of the program.
Worked out from that, 8,400 words take about 17 minutes, 20,000 about 41; clean text takes 20 to 40 s
per 1,000 words. Killed with `kill -9` in piece 11 of 27: all 36 changes were there again, and it went
on. A recording was sent in the middle and answered at once, and the job went on; it held only
silence, so no speech model was loaded.

One hour of Qwen4 35B on this computer does about 9,000 words full of mistakes (330 s per 1,000 in
English, 420 to 490 in Turkish and German, 24 mistakes in 1,000 words) and about 48,000 of clean text
(75 s per 1,000, 712 words). E4B is about three times as fast.

## What each strategy says about itself

Word for word in `src/editing/rules.rs`:

- `quick`: "Reads the text once and shows every mistake it thinks it sees; only changes of wording are looked at twice. In our test it found hardly more than Careful, with twice as many needless changes."
- `careful`: "Looks at every change twice, the second time without knowing which version is yours, and drops what is no clear improvement. It misses mistakes: in our tests a quarter with Qwen4 35B, about half with Gemma 4 E4B."
- `thorough`: "First notes what happens in the text, then works like Careful, and goes over the pieces that changed once more. Takes longer; in our one small test it found no more than Careful."

"A quarter" is 6 of 24, "about half" 50 of 91; "hardly more" 41 against 38 of 85, "twice as many" 13
against 6; "one small test" 19 mistakes.

## What this round changed

| Seen | Changed |
|---|---|
| Qwen4 gave its reasons for an English text in German | The first example is English for English texts. E4B on 2 passages of tune.txt: 6 of 7 found, 5 of 7 before. A reason clearly in another language is left out |
| Article made 3 changes to clean text, none better ("his sole assign" to "assignee") | What is called a mistake has to pass the look for mistakes; taste has a look, examples and a margin of its own |
| E4B is as sure of a bad cut ("and everyone looked disappointed", 3.0) as of a good one ("in order to be able to", 2.3) | Code decides: repetition that is not doubled words stays |
| "whaur" to "where", "wouldnae" to "would not" | In a speech, or with a narrator who talks so, dialect is not corrected |
| Old commas removed, or made semicolons | Not at the levels `mistakes` and `light` |
| "neighborhod" to "neighborhood" | In the spelling of the text, when that is clear |
| `quick` showed every idea about style | Those are looked at twice there too |
| - | A longer list of the wording of AI, also "not only", "zudem", "bununla birlikte" (`src/editing/voice.rs`) |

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

- E4B misses about half: "a inch", "it's doors", "forgoten" beside mistakes it found.
- A slip is mended into the wrong tense when only the sentence before would tell: "It dont drop" to
  "doesn't" in a story told in the past.
- A rare right word becomes a common wrong one: a drawer "planed" to "planned", "had it by the wheels"
  to "had grown around". The second look agreed.
- "the solicitor's", an office, loses its ending; "his sole assign", a law term, was changed
  in Proofreading as well.
- The new rule for repetition also keeps some that are clumsy. The lists of dialect are short.
- The clumsy sentences with an agent hidden ("will be made by the committee") are found, and the second look
  of E4B refuses most of them: 3 of 16 changes stayed.

## Again

    flock /tmp/vocalink-heavy.lock nice -n 15 python3 experiments/editing/run.py app gemma-4-e4b \
        experiments/editing/final.txt /tmp/final --seconds 100     # again until all are "done"
    python3 experiments/editing/run.py show /tmp/final-careful.jsonl /tmp/final-without-look.jsonl --list
    PROGRAMS=FOLDER python3 experiments/editing/long.py gemma-4-e4b /tmp/long    # under the same lock, until "done"
