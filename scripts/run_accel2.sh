#!/bin/bash
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
D=${OUT:-data/v3}; mkdir -p "$D" .run
PR="--profile $D/profile.jsonl --rtt $D/rtt.jsonl"
# E5b (PREREG D5, H2b/H3b): CPU-bound VisionFive with CNN + MLP functions, 60 scenarios, seed 52
scripts/wifi_probe.sh v3_accel2 2 raspi visionfive2 & WP=$!
: > $D/place_accel2.jsonl
$C exp-place --scenarios 60 --seed 52 --dur 12 --warm 3 --family accel2 --policies ours,least-loaded,greedy,local $PR --out $D/place_accel2.jsonl > .run/accel2.log 2>&1
kill $WP; echo done > .run/accel2.done
