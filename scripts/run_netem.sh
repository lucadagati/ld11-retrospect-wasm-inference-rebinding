#!/bin/bash
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
D=${OUT:-data/v3}; mkdir -p "$D" .run
PR="--profile $D/profile.jsonl --rtt $D/rtt.jsonl"
# E4 (PREREG.md H4): crossover and impairment failover, agent-emulated and real (tc netem) back to back, same settings as the paper
scripts/wifi_probe.sh v3_netem 2 raspi visionfive2 & WP=$!
for mode in emulated real; do
  if [ $mode = real ]; then export R2_NETEM=scripts/impair_real.sh; else unset R2_NETEM; fi
  : > $D/crossover_$mode.jsonl; $C exp-crossover $PR --out $D/crossover_$mode.jsonl > .run/netem_cross_$mode.log 2>&1
  : > $D/failover_$mode.jsonl
  for pol in static-remote static-local adaptive; do
    $C exp-failover --policy $pol --kind impair --home vf2 --model mlp4096 --rate 20 --slo 70 --peer rpi4 --backend litert --dur 80 --fail-at 20 --heal-at 50 $PR --out $D/failover_$mode.jsonl >> .run/netem_fail_$mode.log 2>&1
  done
done
unset R2_NETEM; scripts/impair_real.sh rpi4 0 0 0; scripts/impair_real.sh vf2 0 0 0
kill $WP; echo done > .run/netem.done
