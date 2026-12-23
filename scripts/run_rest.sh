#!/bin/bash
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
echo "== crossover"; : > data/crossover.jsonl
$C exp-crossover --widths 256,512,1024,2048,4096 --delays 0,10,20,40,80 --out data/crossover.jsonl
echo "== failover"; : > data/failover.jsonl
for rep in 1 2 3; do for kind in impair partition; do for pol in static-remote static-local adaptive; do
  $C exp-failover --policy $pol --kind $kind --home vf2 --model mlp4096 --rate 20 --slo 70 --peer rpi4 --backend litert --dur 80 --fail-at 20 --heal-at 50 --out data/failover.jsonl
done; done; done
echo "== tamper"; scripts/tamper_test.sh > data/tamper.txt 2>&1
echo "== done"
