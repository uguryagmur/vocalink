#!/bin/bash
# The measurement of RESULTS.md on the held-out cases, one model after the other:
#     experiments/assistant/final.sh [name ...]      (all names below without any)
# Each run waits for the lock, is stopped by the watchdog of run.py before memory
# gets short, and is kept in $CACHE/runs/final-NAME.jsonl; what is there is not
# measured again. SECONDS_EACH=90 stops each run after so long. Ends with the table, also in $CACHE/runs/final.md.
cd "$(dirname "$0")" || exit 1
CACHE=${CACHE:-$HOME/.cache/vocalink-models}
NEW=${NEW:-$CACHE/helper-new}   # target/release/vocalink-assistant of the measured code
OLD=${OLD:-$CACHE/helper-old}   # the same of version 0.2
runs=$CACHE/runs

measure() { # NAME CASES HELPER MODEL [more for run.py]
  local name=$1 cases=$2 helper=$3 model=$4 out=$runs/final-$1.jsonl; shift 4
  [ "$(cat "$out" 2>/dev/null | wc -l)" = "$cases" ] && return
  for folder in "$CACHE" ../../data/models; do [ -f "$folder/$model" ] && model=$folder/$model; done
  echo "$(date +%T) $name"
  flock /tmp/vocalink-heavy.lock nice -n 15 timeout 3600 python3 run.py decide "$model" heldout.tsv \
    --helper "$helper" --save "$out" ${SECONDS_EACH:+--seconds $SECONDS_EACH} "$@" > "$runs/final-$name.log" 2>&1 || echo "$name did not finish: $(tail -1 "$runs/final-$name.log")"
}

one() {
  case $1 in
    e2b) measure e2b 330 "$NEW" gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf ;;
    e4b) measure e4b 330 "$NEW" gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf ;;
    qwen4b) measure qwen4b 330 "$NEW" Qwen3.5-4B-Q4_K_M.gguf ;;
    old-qwen4b) measure old-qwen4b 330 "$OLD" Qwen3.5-4B-Q4_K_M.gguf ;;
    qwen2b) measure qwen2b 330 "$NEW" Qwen3.5-2B-Q4_K_M.gguf ;;
    # Margins from the tuning cases, as low as no story sentence allows.
    lfm3) measure lfm3 330 "$NEW" LFM3-1.7B-Q8_0.gguf --margins=-12,-2.7,-2.7 ;;
    lfm3-abliterated) measure lfm3-abliterated 330 "$NEW" LFM3-1.7B-Heretic-Abliterated-Q8_0.gguf --margins=-12,-3.2,-3.2 ;;
    gemma26b) measure gemma26b 330 "$NEW" gemma-4-26B-A4B-it-qat-UD-Q4_K_XL.gguf ;;
    # Too slow on a processor for all cases: a random half, the same for both.
    qwen9b) measure qwen9b 165 "$NEW" Qwen3.5-9B-Q4_K_M.gguf --sample 165 ;;
    # Its margins come from the tuning cases: QWEN4=first,maybe,sure
    qwen4) [ "$QWEN4" ] || { echo "qwen4 needs QWEN4=first,maybe,sure"; return; }
      measure qwen4 165 "$NEW" Qwen4-35B-A3B-UD-IQ2_M-00001-of-00002.gguf --sample 165 --margins="$QWEN4" ;;
    *) echo "no model called $1" ;;
  esac
}

for name in ${*:-e4b e2b lfm3 lfm3-abliterated qwen4b old-qwen4b qwen2b gemma26b qwen9b qwen4}; do one "$name"; done
{ python3 run.py table "$runs"/final-*.jsonl; grep -h "^start\|WATCHDOG" "$runs"/final-*.log /dev/null; } | tee "$runs/final.md"
