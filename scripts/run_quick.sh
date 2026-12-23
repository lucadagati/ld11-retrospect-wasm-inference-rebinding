#!/bin/bash
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
echo "== attacks"; : > data/attacks.jsonl
$C attack --dev rpi4 --out data/attacks.jsonl; $C attack --dev vf2 --out data/attacks.jsonl; $C attack --dev coral --ssh none --out data/attacks.jsonl
echo "== crash"; : > data/crash.jsonl
python3 scripts/crashtest.py rpi4 30 data/crash.jsonl > .run/crash_rpi4.log 2>&1
python3 scripts/crashtest.py vf2 30 data/crash.jsonl > .run/crash_vf2.log 2>&1
python3 scripts/crashtest.py coral 20 data/crash.jsonl > .run/crash_coral.log 2>&1
echo "== crossover"; : > data/crossover.jsonl
$C exp-crossover --out data/crossover.jsonl
echo "== failover"; : > data/failover.jsonl
for kind in impair partition; do for pol in static-remote static-local adaptive; do
  $C exp-failover --policy $pol --kind $kind --home vf2 --model mlp4096 --rate 20 --slo 70 --peer rpi4 --backend litert --dur 80 --fail-at 20 --heal-at 50 --out data/failover.jsonl
done; done
echo "== done"
