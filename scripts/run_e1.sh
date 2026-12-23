#!/bin/bash
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"
D=${OUT:-data/v3}; mkdir -p "$D" .run
PR="--profile $D/profile.jsonl --rtt $D/rtt.jsonl"
# E1 (PREREG.md): RTT probes, back-to-back and open-loop profiles of every engine (FPGA included), FPGA through the agents
scripts/wifi_probe.sh v3_e1 2 raspi visionfive2 & WP=$!
: > $D/rtt.jsonl; $C rtt --n 300 --out $D/rtt.jsonl > .run/e1_rtt.log 2>&1
: > $D/profile.jsonl; $C profile-all --n 300 --widths 64,128,256,512,1024,2048,4096,cnn8,cnn16,cnn32,cnn64,cnn128 --out $D/profile.jsonl > .run/e1_profile.log 2>&1
: > $D/profile_open.jsonl; $C profile-open --profile $D/profile.jsonl --out $D/profile_open.jsonl > .run/e1_open.log 2>&1
: > $D/fpga_agent.jsonl; python3 scripts/profile_fpga.py $D/fpga_agent.jsonl 1000 > .run/e1_fpga.log 2>&1
kill $WP; echo done > .run/e1.done
