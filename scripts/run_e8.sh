#!/bin/bash
# E8 (PREREG D6): run on the Mac mini (USB to the ESP32, same LAN as the boards), after scripts/e8_prepare.sh on the
# controller. The WiFi password is read once from the Keychain and only piped to the device driver.
set -uo pipefail
cd "$(dirname "$0")/.."
: "${R2_WIFI_SSID:?set R2_WIFI_SSID to the WiFi network name}"
SRV=DAgati-LXC-ml; RR=ResearchActivities/LD11/r2
PORT=${E8_PORT:-/dev/cu.usbserial-0001}; OUT=${OUT:-data/v3/e8_device.jsonl}; PY=${E8_PY:-$HOME/mcu/.venv/bin/python}
pin() { ssh $SRV "cd $RR && python3 -c \"import json;print(bytes(next(d for d in json.load(open('.run/ctl/inventory.json')) if d['name']=='$1')['enrolled']['cert_sha']).hex())\""; }
ssh $SRV "test -e $RR/.run/e8.prepared" || { echo "run scripts/e8_prepare.sh on the controller first (after the E2-E5 queue)"; exit 1; }
# E8_PART=b repeats only E8b (tag E8B_TAG); E8_AFTER=<marker> first waits for .run/<marker> on the controller
PART=${E8_PART:-ab}; BTAG=${E8B_TAG:-e8b_rebind}
[ -z "${E8_AFTER:-}" ] || while ! ssh $SRV "test -e $RR/.run/$E8_AFTER"; do sleep 120; done
# the boards are shared with E3 (run_at.sh on the controller): wait for a running slot, then hold them
while ssh $SRV "test -e $RR/.run/boards.e3"; do echo "E3 slot running, waiting"; sleep 120; done
ssh $SRV "touch $RR/.run/e8.running"; trap "ssh $SRV 'rm -f $RR/.run/e8.running'" EXIT
PR=$(pin rpi4); PV=$(pin vf2)
# a copy in the login keychain (service r2-wifi, readable by /usr/bin/security) avoids the admin prompt of the System keychain
PW=$(security find-generic-password -s r2-wifi -a "$R2_WIFI_SSID" -w 2>/dev/null || security find-generic-password -D "AirPort network password" -a "$R2_WIFI_SSID" -w) || { echo "no WiFi password from the Keychain"; exit 1; }
run() { printf '%s\n' "$PW" | LOCAL_OK=1 $PY scripts/e8_device.py "$PORT" "$OUT" "$@"; }
PI="host=192.168.0.101 port=7000 pin=$PR"; VF="host=192.168.0.149 port=7000 pin=$PV"
# E8a: call path, 1000 calls at 10 Hz per configuration
if [[ $PART == *a* ]]; then
run $PI app=e8-mlp64 n=1000 rate=10 ps=0 tag=e8a_rpi4_mlp64 timeout=300
[ -s "$OUT" ] || { echo "first E8 run produced no rows: stopping"; exit 1; }
run $PI app=e8-mlp512 n=1000 rate=10 ps=0 tag=e8a_rpi4_mlp512 timeout=300
run $VF app=e8-mlp512-fpga n=1000 rate=10 ps=0 tag=e8a_vf2_fpga_mlp512 timeout=300
run $PI app=e8-mlp512-fpga n=1000 rate=10 ps=0 tag=e8a_rpi4_remote_vf2fpga_mlp512 timeout=300
run $PI app=e8-mlp512-tpu n=1000 rate=10 ps=0 tag=e8a_rpi4_remote_tpu_mlp512 timeout=300
run $PI app=e8-mlp64 n=1000 rate=10 ps=1 tag=e8a_rpi4_mlp64_ps timeout=300
fi
# E8b: rebinding on the device, 4 phases of 300 calls at 5 Hz; real delay towards the device in phase 3
IP=$(tail -1 "$OUT" | python3 -c "import sys,json;print(json.loads(sys.stdin.read())['ip'])")
trap "ssh $SRV 'cd $RR && scripts/netem.sh rpi4 clear' >/dev/null 2>&1; ssh $SRV 'rm -f $RR/.run/e8.running'" EXIT
run $PI app=e8-mlp512 mode=rebind model=mlp512 n=1200 rate=5 slo=100/20/20/20 ps=0 tag=$BTAG timeout=900 \
    "on600=ssh $SRV 'cd $RR && scripts/netem.sh rpi4 apply $IP 60 0 0'" "on900=ssh $SRV 'cd $RR && scripts/netem.sh rpi4 clear'"
N=$(grep -c "\"$BTAG\"" "$OUT" || true); [ "${N:-0}" -gt 0 ] || { echo "no E8b rows: not marking E8 as done"; exit 1; }
rsync -a "$OUT" $SRV:$RR/$OUT; ssh $SRV "echo done > $RR/.run/e8.done"
