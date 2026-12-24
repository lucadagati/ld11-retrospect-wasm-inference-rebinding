#!/bin/bash
# Functional test of the E8 client before the boards are free: a test agent on the controller host (127.0.0.1:7900,
# state in /tmp/e8t2), exposed on the Mac mini LAN port 7901 through a reverse ssh tunnel and scripts/tcp_relay.py.
cd "$(dirname "$0")/.."
B=target-e8/release; S=/tmp/e8t2; C="$B/r2-ctl --state $S/ctl"
rm -rf $S; mkdir -p $S/ctl/devices; cp -a .run/ctl/devices/esp32 $S/ctl/devices/
$C add loc 127.0.0.1:7900 > /dev/null
$B/r2-agent serve --dir $S/agent --listen 127.0.0.1:7900 --bundle $S/ctl/bundle-loc.json --board host > $S/agent.log 2>&1 & AG=$!
sleep 1; $C enroll loc; $C peers
$C deploy loc --app e8-mlp64 --models mlp64 --wasm guests/wasm/g-nn.wasm | cut -c1-60
python3 -c "import hashlib;print('agent pin', hashlib.sha256(open('$S/agent/ident/cert.der','rb').read()).hexdigest())" 2>/dev/null || ls $S/agent
ssh -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=5 -R 127.0.0.1:7902:127.0.0.1:7900 coralmac & TU=$!
trap 'kill $AG $TU' EXIT
wait $TU
