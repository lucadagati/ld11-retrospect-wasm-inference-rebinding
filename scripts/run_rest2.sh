#!/bin/bash
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
echo "== tamper"; scripts/tamper_test.sh > data/tamper.txt 2>&1
echo "== failover"
for rep in 1 2 3; do for kind in impair partition; do
  $C exp-failover --policy adaptive --kind $kind --home vf2 --model mlp4096 --rate 20 --slo 70 --peer rpi4 --backend litert --dur 80 --fail-at 20 --heal-at 50 --out data/failover.jsonl
done; done
echo "== done"
