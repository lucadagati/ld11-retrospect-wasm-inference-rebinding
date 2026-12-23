#!/bin/bash
# confirmatory replication of the crowd family on the rebooted testbed: fresh seed, 40 scenarios
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
: > data/place_crowd3.jsonl
$C exp-place --scenarios 40 --seed 31 --dur 12 --warm 3 --family crowd --policies ours,local,least-loaded --out data/place_crowd3.jsonl > .run/crowd3.log 2>&1
echo done > .run/crowd3.done
