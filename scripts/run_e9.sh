#!/bin/bash
# E9 (PREREG D11): faster FPGA link (event character + 6 Mbaud bitstream), accel2 family, H2c/H3c.
# 1. E1 profiles with the new link into data/v4 (VisionFive rows lost to connection timeouts re-measured, as in D4)
# 2. design check on pilot seed 99 (plans only): ours must bind >= 1 function to vf2:fpga in >= 10 of 30 scenarios,
#    otherwise E9 is not run (.run/e9.failed) and nothing is tuned
# 3. 60 scenarios, seed 53, policies ours,least-loaded,greedy,local -> data/v4/place_accel2.jsonl, .run/e9.done
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
D=data/v4; mkdir -p "$D" .run
rm -f .run/e9.done .run/e9.failed
scripts/wifi_probe.sh v4_e9 2 raspi visionfive2 & WP=$!
trap 'kill $WP 2>/dev/null' EXIT
echo "[$(date '+%F %T')] profiles"
: > $D/rtt.jsonl; $C rtt --n 300 --out $D/rtt.jsonl > .run/e9_rtt.log 2>&1
: > $D/profile.jsonl; $C profile-all --n 300 --widths 64,128,256,512,1024,2048,4096,cnn8,cnn16,cnn32,cnn64,cnn128 --out $D/profile.jsonl > .run/e9_profile.log 2>&1
python3 scripts/profile_fill.py $D/profile.jsonl .run/e9_profile.log 300 > .run/e9_fill.log 2>&1
: > $D/profile_open.jsonl; $C profile-open --profile $D/profile.jsonl --out $D/profile_open.jsonl > .run/e9_open.log 2>&1
: > $D/fpga_agent.jsonl; python3 scripts/profile_fpga.py $D/fpga_agent.jsonl 1000 > .run/e9_fpga.log 2>&1
grep -c '"node":"vf2"' $D/profile.jsonl | sed 's/^/vf2 profile rows: /'
PR="--profile $D/profile.jsonl --rtt $D/rtt.jsonl"
echo "[$(date '+%F %T')] design check (seed 99, dry)"
$C exp-place --scenarios 30 --seed 99 --family accel2 --policies ours,least-loaded,greedy,local --dry 1 $PR --out /dev/null > .run/e9_design.jsonl 2> .run/e9_design.log
K=$(python3 - <<'PY'
import json
s = {r["scenario"] for r in map(json.loads, (l for l in open(".run/e9_design.jsonl") if l.startswith("{")))
     if r["policy"] == "ours" and r["resource"] == "vf2:fpga"}
print(len(s))
PY
)
echo "design check: ours uses vf2:fpga in $K of 30 scenarios (criterion >= 10)" | tee .run/e9_design.txt
if [ "${K:-0}" -lt 10 ]; then echo "criterion failed: E9 not run" | tee -a .run/e9_design.txt; echo failed > .run/e9.failed; exit 0; fi
echo "[$(date '+%F %T')] E9 run (seed 53)"
: > $D/place_accel2.jsonl
$C exp-place --scenarios 60 --seed 53 --dur 12 --warm 3 --family accel2 --policies ours,least-loaded,greedy,local $PR --out $D/place_accel2.jsonl > .run/e9_place.log 2>&1
echo "[$(date '+%F %T')] rows: $(wc -l < $D/place_accel2.jsonl)"
echo done > .run/e9.done
