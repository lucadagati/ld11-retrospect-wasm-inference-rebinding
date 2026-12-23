#!/bin/bash
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
D=${OUT:-data/v3}; mkdir -p "$D" .run
PR="--profile $D/profile.jsonl --rtt $D/rtt.jsonl"
# E5 (PREREG.md H2/H3): accelerator-mix family, 60 scenarios, seed 51
scripts/wifi_probe.sh v3_accel 2 raspi visionfive2 & WP=$!
: > $D/place_accel.jsonl
$C exp-place --scenarios 60 --seed 51 --dur 12 --warm 3 --family accel --policies ours,least-loaded,greedy,local $PR --out $D/place_accel.jsonl > .run/accel.log 2>&1
kill $WP; echo done > .run/accel.done
