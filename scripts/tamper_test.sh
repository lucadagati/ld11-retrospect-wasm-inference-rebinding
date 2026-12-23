#!/bin/bash
# Replace the agent binary on a board with a one-byte-modified copy (same state dir and key), then attest: the controller must flag it.
cd "$(dirname "$0")/.."
H=rpi4; BIN=target/aarch64-unknown-linux-gnu/release/r2-agent
C="target/release/r2-ctl --state .run/ctl"
EXP=$(sha256sum $BIN | cut -d' ' -f1)
echo "genuine:"; $C attest $H --expect $EXP
cp $BIN /tmp/r2-agent.tampered; printf '\0' >> /tmp/r2-agent.tampered
scp -q /tmp/r2-agent.tampered $H:~/r2/r2-agent.tampered
ssh $H 'cd ~/r2 && pkill -x r2-agent; sleep 1; chmod +x r2-agent.tampered; (setsid nohup ./r2-agent.tampered serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json --board rpi4 --worker litert=127.0.0.1:7102 > agent.log 2>&1 < /dev/null &)'
sleep 3
echo "tampered binary running:"; for i in $(seq 1 20); do $C attest $H --expect $EXP 2>/dev/null && break; sleep 1; done
ssh $H 'cd ~/r2 && pkill -x r2-agent.tamper; sleep 1; rm -f r2-agent.tampered; (setsid nohup ./r2-agent serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json --board rpi4 --worker litert=127.0.0.1:7102 > agent.log 2>&1 < /dev/null &)'
sleep 3
echo "restored:"; for i in $(seq 1 30); do $C attest $H --expect $EXP 2>/dev/null && break; sleep 1; done
