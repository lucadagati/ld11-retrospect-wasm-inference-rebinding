#!/bin/bash
# E8 (PREREG D6) preparation on the controller, only after the other campaigns: agents with Call and the device role
# on rpi4 and vf2 (and the controller binary), the device in the signed peer list, the E8 functions, and a check with the device identity.
set -euo pipefail
cd "$(dirname "$0")/.."
B=target-e8/release; C="$B/r2-ctl --state .run/ctl"; W=guests/wasm/g-nn.wasm
for t in aarch64-unknown-linux-gnu riscv64gc-unknown-linux-gnu; do
  [ -e target/$t/release/r2-agent.pre-e8 ] || cp -p target/$t/release/r2-agent target/$t/release/r2-agent.pre-e8
  cp target-e8/$t/release/r2-agent target/$t/release/r2-agent
done
[ -e target/release/r2-ctl.pre-e8 ] || cp -p target/release/r2-ctl target/release/r2-ctl.pre-e8
cp target-e8/release/r2-ctl target/release/r2-ctl   # same planner; placement rows also carry t_end_ms (E7 join, used from E3 on)
scripts/redeploy.sh rpi4 vf2
sleep 8
$C peers
$C deploy rpi4 --app e8-mlp64 --models mlp64 --wasm $W --binding local:r2q | cut -c1-70
$C deploy rpi4 --app e8-mlp512 --models mlp512 --wasm $W --binding local:r2q | cut -c1-70
$C deploy rpi4 --app e8-mlp512-fpga --models mlp512 --wasm $W --binding remote:vf2:fpga | cut -c1-70
$C deploy rpi4 --app e8-mlp512-tpu --models mlp512 --wasm $W --binding remote:coral:tpu | cut -c1-70
$C deploy vf2 --app e8-mlp512-fpga --models mlp512 --wasm $W --binding local:fpga | cut -c1-70
for x in rpi4:e8-mlp64 rpi4:e8-mlp512 rpi4:e8-mlp512-fpga rpi4:e8-mlp512-tpu vf2:e8-mlp512-fpga; do
  n=${x%%:*}; a=${x#*:}
  $C device-call $n --device esp32 --app $a --n 20 --rate 50 2>&1 | python3 -c "
import sys, json
rs=[json.loads(l) for l in sys.stdin if l.startswith('{')]; e=sorted(r['e2e_us'] for r in rs)
print('$x', 'calls', len(rs), 'controller e2e p50 us', e[len(e)//2] if e else None)"
done
python3 -c "
import json
for d in json.load(open('.run/ctl/inventory.json')):
    if d['name'] in ('rpi4','vf2'): print(d['name'], 'pin', bytes(d['enrolled']['cert_sha']).hex())"
touch .run/e8.prepared
