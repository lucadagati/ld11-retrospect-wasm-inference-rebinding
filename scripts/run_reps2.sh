#!/bin/bash
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
D=${OUT:-data/v3}; mkdir -p "$D" .run
PR="--profile $D/profile.jsonl --rtt $D/rtt.jsonl"
# E3 (PREREG.md): one repetition (slot = morning|afternoon|night) of the first 10 scenarios of the four families
slot=${1:?slot}; P=ours,least-loaded,local,greedy
scripts/wifi_probe.sh v3_reps_$slot 2 raspi visionfive2 & WP=$!
for fs in mixed:1 stress:2 cnn-mixed:5 cnn-stress:6; do f=${fs%:*}; s=${fs#*:}
  : > $D/rep_${slot}_$f.jsonl
  $C exp-place --scenarios 10 --seed $s --dur 12 --warm 3 --family $f --policies $P $PR --out $D/rep_${slot}_$f.jsonl > .run/rep_${slot}_$f.log 2>&1
done
kill $WP; echo done > .run/reps_$slot.done
