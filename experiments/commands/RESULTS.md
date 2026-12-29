# Spoken commands: measured results (history)

From the first versions. It is not about today's models, and its programs and case
files are gone (git history has them). Kept for what it taught. `speech_outputs.tsv`
is what five speech models wrote for synthetic voices; some tests in
`src/speech/commands.rs` take their inputs from it.

The question: is a doubtful "period" or "comma" a command or part of the story?
Linux, processor only, 8 threads; nothing measured on a Mac. 46 cases chose the
prompt, 83 were kept aside.

| Judge | Tune /46 | Kept aside /83 | Seconds per question |
|---|---|---|---|
| rules alone | 40 | 63 | - |
| Qwen3.5 0.8B | 34 | 65 | 0.15 |
| Qwen3.5 2B | 40 | 73 | 0.3 |
| Granite 4.2 3B | 40 | 74 | 0.8 |
| Gemma 4 E2B | 39 | 77 | 0.4 |
| Qwen3.5 4B | 44 | 79 | 0.8 |
| Qwen3.5 9B | 46 | 80 | 1.5 |

These figures are from before a word had to be kept on weak evidence.

## Lessons

- A lost story word is worse than a command left as words. So a word is removed
  only on strong evidence, and "yes" must beat "no" by a margin.
- On plain dictated commands a model did not beat the rules. It helps with story
  text that contains command words.
- Most wrong results on real speech output were commands the speech model had
  misheard, Turkish ones from synthetic voices above all.
- Other commands in the same passage confuse the judge as raw words: type those
  already decided as marks in the text around the phrase.
- Five question forms were tried. Asking how a typist would write it beat asking
  whether the bracketed phrase is a command.
- The model reads the fixed start of the prompt once; restoring that state for
  each question took one judge from 3 s to 0.3 s.
