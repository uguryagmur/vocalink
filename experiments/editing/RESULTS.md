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

With the real program (`run.py app`, `long.py`), 8,192 tokens of context, on 29 December 2026 with the
code of 6dce314 (the last version; only the marked rows are older). "Needless" counts every change
that mends none of the known mistakes, "wrong" one at a mistake that does not give the right form.
`quick` is the `careful` run with what the second look dropped.

### Proofreading, texts with mistakes

All 21 passages of `final.txt`, which nothing was tuned on (3,902 words, 83 mistakes).

| Model, strategy | Found | English | German | Turkish | Wrong | Needless | s per 1,000 words |
|---|---|---|---|---|---|---|---|
| Qwen4 35B, `careful` | 52 of 83 = 63 % | 39 of 61 | 7 of 13 | 6 of 9 | 2 | 1 = 0.3 per 1,000 | 297 |
| Qwen4 35B, `quick` | 62 of 83 = 75 % | | | | 4 | 5 = 1.3 | |
| Gemma 4 E4B, `careful` | 37 of 83 = 45 % | 31 of 61 | 6 of 13 | **0 of 9** | 1 | 1 = 0.3 | 156 |
| Gemma 4 E4B, `quick` | 41 of 83 = 49 % | | | | 2 | 6 = 1.5 | |

E4B in Turkish was tried again on `tune.txt`: 2 of 7. It works there, but sees next to nothing.
`thorough` (older code): the first 4 passages of story.txt with E4B, 6 of 19 mistakes; `careful` found 7.

### Clean texts: every change is needless or worse

| Ruleset, model | Words | Changes, `careful` | `quick` |
|---|---|---|---|
| Proofreading, Qwen4 35B (final.txt) | 3,898 | 1 = 0.3 per 1,000 (Turkish, wrong) | 13 = 3.3 |
| Proofreading, E4B (older code) | 3,900 | 0 | 2 = 0.5 |
| Non-fiction, E4B (tune.txt) | 4,002 | 0 | |
| Letters and e-mail, E4B (tune.txt) | 4,002 | 0 | |
| Plain language, E4B (tune.txt) | 2,769 | 1 = 0.4 per 1,000 (a semicolon for a comma) | |
| Article, E4B (tune.txt, older code) | 2,160 | 0 | |
| Fiction, Qwen4 35B (tune.txt, older code) | 712 | 0 | |

### Correct but clumsy text (clumsy.txt, 388 words), every change read

| Ruleset, model | Changes | Better | Worse |
|---|---|---|---|
| Plain language, E4B | 5 | 5 | 0 |
| Article, E4B | 4 | 3 | 1 ("What will happen is nobody is in a position to say") |
| Non-fiction, E4B | 3 | 3 | 0 |
| Letters and e-mail, E4B | 2 | 2 | 0 |
| Plain language, Qwen4 35B | 10 | 8 | 1, and 1 needless |
| Non-fiction, Qwen4 35B | 12 | 10 | 2 |
| Letters and e-mail, Qwen4 35B | 8 | 7 | 1 |

Qwen4's worse ones: "Where utilisation of the funds for a purpose other than repairs takes place" became
"If the money is used for a purpose other than repairs takes place" (two rulesets: only half of the
sentence was changed, and the second look let it pass), "Your aunt cheats" became "cheated", and "applicants
submit prior to 31 March" lost what they submit. Needless: "before the Friday" in a letter.

The margin of the second look for style was chosen on 25 changes, 16 of them from clumsy.txt, so this
table is where it was tuned, not a check of it. Fiction with E4B was not measured.

### A long text

E4B, `careful`, the 8,423 words of `long.py`, with 156 mistakes: **edited to the end** in 26 minutes
(185 s per 1,000 words; 13 starts of the program). 74 mistakes found, 6 mended wrongly, 12 needless
changes = 1.4 per 1,000; `quick` would have 81, 8 and 29. Killed with `kill -9` in piece 11 of 27: all
35 changes were there again, and it went on. A recording sent in the middle was answered at once; it
held only silence, so no speech model was loaded.

So 20,000 words full of mistakes take about an hour with E4B and 100 minutes with Qwen4; clean text goes
faster (E4B 37 s, Qwen4 118 s per 1,000 words).

### Publishing house

Qwen4 35B, ruleset “Fiction”, on `book.txt`: the story of `story.txt` (1,933 words, 38 mistakes) with five
contradictions put in. One text, so these are examples more than rates.

| Run | Mistakes repaired | Wrong | Needless changes | Questions, of which about what was put in | s per 1,000 words |
|---|---|---|---|---|---|
| Read, edit, go over what changed | 19 of 38 | 1 | 0 | 5, of which 2 | 475 |
| The same with a proofreading of everything, and earlier lines word for word | 19 of 38 | 1 | 0 | 8, of which 3 (beard, spring burial, gloves) | 591 |

- The proofreading found the same mistakes again and no more, for a quarter more time. It stays, because the
  second run is one text; if a longer one says the same, it should go.
- Of the other questions one was right about the story itself (forty or forty-one years); the rest a reader
  could answer. A question changes nothing.
- **Why half was missed:** of 10 changes the second look threw out, 8 were right. Its margin was set with E4B.
  Qwen4 on every second passage of `tune.txt`, all its proposals looked at twice:

| The new version ahead by more than | Repairs | Wrong | Needless, texts with mistakes | Needless, clean texts |
|---|---|---|---|---|
| 1.0 (as before) | 29 | 1 | 0 | 0 |
| 0.5 | 32 | 1 | 1 | 0 |
| **0** | 33 | 1 | 1 | 0 |
| -2 | 33 | 2 | 3 | 0 |

  So this strategy uses 0. The scores of the story say 3 more repairs with it (22 of 38); the whole run was not
  made again. `careful` keeps 1.0, because its numbers above were measured with it.
- `questions.txt` (`questions.py`): all of 8 contradictions asked about, no question in 8 pieces without one,
  8 s for a piece. The margin was chosen on these, so this is where it was tuned.
- About 100,000 words would take 16 hours at this pace. That long a run was not made.

## What each strategy says about itself

Word for word in `src/editing/rules.rs`:

- `quick`: "Reads the text once and shows every mistake it thinks it sees; only changes of wording are looked at twice. In our tests it found up to a fifth more mistakes than Careful, with more than twice as many needless changes."
- `careful`: "Looks at every change twice, the second time without knowing which version is yours, and drops what is no clear improvement. It misses mistakes: in our tests more than a third with Qwen4 35B, more than half with Gemma 4 E4B, and in Turkish nearly all with Gemma 4 E4B."
- `thorough`: "First notes what happens in the text, then works like Careful, and goes over the pieces that changed once more. Takes longer; in our one small test it found no more than Careful."

"More than a third" is 31 of 83, "more than half" 46 of 83 and 82 of 156, "nearly all" 14 of 16; "a fifth"
62 against 52 (Qwen4; E4B a tenth), "more than twice" 29 against 12, 13 against 1; "one small test" 19
mistakes.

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
The margin was set with E4B and is used for every model, except by the publishing house (above).

## What is left

- E4B misses more than half: "a inch", "it's doors", "forgoten" beside mistakes it found.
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
