#!/bin/bash
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
D=${OUT:-data/v3}; mkdir -p "$D" .run
PR="--profile $D/profile.jsonl --rtt $D/rtt.jsonl"
# E2 (PREREG.md H1): confirmatory crowd sample on the four-engine testbed, 80 scenarios, seed 41
scripts/wifi_probe.sh v3_crowd4 2 raspi visionfive2 & WP=$!
: > $D/place_crowd4.jsonl
$C exp-place --scenarios 80 --seed 41 --dur 12 --warm 3 --family crowd --policies ours,least-loaded,local $PR --out $D/place_crowd4.jsonl > .run/crowd4.log 2>&1
kill $WP; echo done > .run/crowd4.done
