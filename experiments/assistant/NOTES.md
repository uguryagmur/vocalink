# Running notes (second worker) — delete at the end
- 19:20 dropped and deleted: granite, LFM2.5, d1, LFM3-Q4, Ministral 8B (AUC .966, slower and worse than E4B). Tools of first worker: /tmp/w/m.sh, sep.py. 'k' = the prompt in the source now.
- Plan: full tuning (tuning+cases_tune+cases_heldout) with margins low, sweep -> margins; Qwen4 UD-IQ2_M at revision b068eecc (complete, "v3.5"); then heldout.tsv ONCE.
- Full tuning (351 single-kind passages), prompt k: E4B AUC .974, Ministral 3B .948 (runs/f-*.jsonl, margins -8 = calls for all). Hardest story: several short orders ("Peel the potatoes. Cut them into cubes...").
- NEVER run with margins -8 again: 20+ min per model. Scores only (--margins 1e6,1e6) is about 2.5 min; calls only for passages that pass.
- Qwen4 UD-IQ2_M file 1 downloaded (sha 8d1e8959...), file 2 (11.5 GB) still to get.
- FOUND (tuning): a second, short question ("app or book?", no tools, 16 examples; /tmp/w/second.py) only for sentences where the first says instruction; score = first + 0.5*second. Single sentences, instructions found with 0 story over: E4B 0.74 -> 0.95 (AUC .998), Ministral 3B 0.24 -> 0.73 (.989). Costs 0.25 s, only when first > floor. Building it into llm/src/decide.rs + prompts.rs.
- Built into decide.rs (helper6). /tmp/w/scr.sh PREFIX EVERY name:file; sep2.py. Every 3rd tuning case (60+56): E2B .994/0.26 s, Qwen4B .999/1.1 s, E4B 1.000/0.70 s. LFM3, heretic, Qwen2B need a lower floor than -3 (rerun with 'b-').
- With low floor: LFM3 .816 (finds 43 % with 0 story), heretic .794 (37 %), Qwen2B .801 (17 %) => E2B is the small one. LFM3 licence lfm1.0; languages listed: en ar zh fr de it ja ko pt es vi th id hi ru pl (no tr).
- Next: calls quality ('c-' runs, every 3), 9B/12B/26B scores ('a-'), Qwen4, then full tuning for finalists, margins, heldout once.
