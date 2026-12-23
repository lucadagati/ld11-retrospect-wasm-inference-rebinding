#!/bin/bash
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
: > data/place_fb_stress.jsonl; : > data/place_fb_mixed.jsonl
$C exp-place --scenarios 24 --seed 3 --dur 12 --warm 3 --family stress --policies ours,ours-fb,local --out data/place_fb_stress.jsonl > .run/fb_stress.log 2>&1
$C exp-place --scenarios 20 --seed 4 --dur 12 --warm 3 --family mixed --policies ours,ours-fb,local --out data/place_fb_mixed.jsonl > .run/fb_mixed.log 2>&1
echo done > .run/fb.done
