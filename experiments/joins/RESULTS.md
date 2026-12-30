# Does a pause end the sentence?

A speech model hears one passage at a time and ends each with a full stop.
`run.py` cuts texts whose punctuation is known, puts that stop and a capital at
the cut, and asks which way of going on is most probable (`likely`). Nothing is
generated, so the model cannot write anything of its own.

Measured on 16 processor cores without a graphics card. A way has to be ahead of
the full stop by a margin of 2 (natural logarithm); a wrongly removed stop is
worse than one that stays.

| Model | Texts | Context | Stops kept | Pauses joined | Comma right | Time |
|---|---|---|---|---|---|---|
| Qwen 3.5 2B | tune, 226 cuts | 300 characters, 8 words | 74 of 77 | 133 of 149 | 121 | 0.8 s |
| Qwen4 35B | tune, 226 cuts | 300 characters, 8 words | 75 of 77 | 143 of 149 | 134 | 2.6 s |
| Qwen4 35B | tune, every 7th | 300 characters, 8 words | 10 of 10 | 23 of 23 | 20 | 2.5 s |
| Qwen4 35B | tune, every 7th | 160 characters, 6 words | 10 of 10 | 23 of 23 | 20 | 1.9 s |
| Qwen4 35B | final, every 6th | 160 characters, 6 words | 13 of 13 | 24 of 26 | 21 | 1.9 s |

- The margin was chosen on `tune`: 0 and 1 remove more real stops, 3 joins less.
- The shorter context was no worse on the same cuts and is quicker, so it is used.
- Capitals were right wherever a pause was joined.
- The samples with every 6th or 7th cut are small: they show no harm, not a rate.
- Weakest language: Turkish, 5 or 6 of 8 real stops kept on `tune`.
- These are written texts. How people really pause was not measured.
- Without a model only plain cases are joined ("walked to the." + "Old harbour"),
  or where the speech model itself went on in small letters.
