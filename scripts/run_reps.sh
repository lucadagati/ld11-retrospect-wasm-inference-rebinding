#!/bin/bash
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
P=ours,local,least-loaded,greedy
for rep in 1 2 3; do
  : > data/rep${rep}_mixed.jsonl; : > data/rep${rep}_stress.jsonl
  $C exp-place --scenarios 10 --seed 1 --dur 12 --warm 3 --family mixed --policies $P --out data/rep${rep}_mixed.jsonl > .run/rep${rep}_mixed.log 2>&1
  $C exp-place --scenarios 10 --seed 2 --dur 12 --warm 3 --family stress --policies $P --out data/rep${rep}_stress.jsonl > .run/rep${rep}_stress.log 2>&1
done
echo done > .run/reps.done
