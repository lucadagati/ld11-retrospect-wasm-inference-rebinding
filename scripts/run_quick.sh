#!/bin/bash
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
# OUT: output directory (default data/, i.e. the published files are overwritten); use e.g. OUT=data/smoke for a check
D=${OUT:-data}; mkdir -p "$D"
echo "== attacks"; : > $D/attacks.jsonl
$C attack --dev rpi4 --out $D/attacks.jsonl; $C attack --dev vf2 --out $D/attacks.jsonl; $C attack --dev coral --ssh none --out $D/attacks.jsonl
echo "== crash"; : > $D/crash.jsonl
python3 scripts/crashtest.py rpi4 30 $D/crash.jsonl > .run/crash_rpi4.log 2>&1
python3 scripts/crashtest.py vf2 30 $D/crash.jsonl > .run/crash_vf2.log 2>&1
python3 scripts/crashtest.py coral 20 $D/crash.jsonl > .run/crash_coral.log 2>&1
echo "== crossover"; : > $D/crossover.jsonl
$C exp-crossover --out $D/crossover.jsonl
echo "== failover"; : > $D/failover.jsonl
for kind in impair partition; do for pol in static-remote static-local adaptive; do
  $C exp-failover --policy $pol --kind $kind --home vf2 --model mlp4096 --rate 20 --slo 70 --peer rpi4 --backend litert --dur 80 --fail-at 20 --heal-at 50 --out $D/failover.jsonl
done; done
echo "== done"
