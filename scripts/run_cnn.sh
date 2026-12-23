#!/bin/bash
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
P=ours,ours-local,local,accel-fit,greedy,random
: > data/place_cnn_mixed.jsonl; : > data/place_cnn_stress.jsonl
$C exp-place --scenarios 20 --seed 5 --dur 12 --warm 3 --family cnn-mixed --policies $P --out data/place_cnn_mixed.jsonl > .run/cnn_mixed.log 2>&1
$C exp-place --scenarios 20 --seed 6 --dur 12 --warm 3 --family cnn-stress --policies $P --out data/place_cnn_stress.jsonl > .run/cnn_stress.log 2>&1
echo done > .run/cnn.done
