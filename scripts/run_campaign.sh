#!/bin/bash
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
: > data/place_mixed.jsonl; : > data/place_stress.jsonl
$C exp-place --scenarios 28 --seed 1 --dur 12 --warm 3 --family mixed --out data/place_mixed.jsonl > .run/place_mixed.log 2>&1
$C exp-place --scenarios 20 --seed 2 --dur 12 --warm 3 --family stress --out data/place_stress.jsonl > .run/place_stress.log 2>&1
echo done > .run/campaign.done
