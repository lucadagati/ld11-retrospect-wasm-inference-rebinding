#!/bin/bash
# usage: redeploy.sh [rpi4|vf2|coral ...]   push agent + worker, restart both (workers under a supervisor loop; state dirs are kept)
cd "$(dirname "$0")/.."
STOP='cd ~/r2 2>/dev/null || cd /home/mendel/cw; pkill -x r2-agent; for f in sup-*.pid worker-*.pid state/worker-*.pid; do [ -f $f ] && kill $(cat $f) 2>/dev/null; done; sleep 1'
for h in "$@"; do
  case $h in
  rpi4)
    scp -q target/aarch64-unknown-linux-gnu/release/r2-agent rpi4:~/r2/r2-agent.new; scp -q tools/worker.py rpi4:~/r2/
    ssh rpi4 "$STOP"'; cd ~/r2; mv r2-agent.new r2-agent; (setsid nohup sh -c "echo \$\$ > sup-7102.pid; while true; do ~/ld7/.venv/bin/python worker.py --engine tflite --models state/library --port 7102 --threads 1 >> worker.log 2>&1; sleep 1; done" > /dev/null 2>&1 < /dev/null &); (setsid nohup ./r2-agent serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json --board rpi4 --worker litert=127.0.0.1:7102 > agent.log 2>&1 < /dev/null &)' ;;
  vf2)
    scp -q target/riscv64gc-unknown-linux-gnu/release/r2-agent vf2:~/r2/r2-agent.new
    ssh vf2 "$STOP"'; cd ~/r2; mv r2-agent.new r2-agent; (setsid nohup ./r2-agent serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json --board vf2 > agent.log 2>&1 < /dev/null &)' ;;
  coral)
    scp -q target/aarch64-unknown-linux-gnu/release/r2-agent tools/worker.py coralmac:/tmp/cw/
    ssh coralmac 'M=~/Library/Python/3.9/bin/mdt; R=~/CoralGoogle/ptyrun.py; python3 $R /tmp/rd.log $M exec "cd /home/mendel/cw; pkill -x r2-agent; for f in sup-*.pid state/worker-*.pid; do [ -f \$f ] && kill \$(cat \$f) 2>/dev/null; done; sleep 1; rm -f r2-agent worker.py" >/dev/null 2>&1; python3 $R /tmp/rd.log $M push /tmp/cw/r2-agent /home/mendel/cw/ >/dev/null 2>&1; python3 $R /tmp/rd.log $M push /tmp/cw/worker.py /home/mendel/cw/ >/dev/null 2>&1; python3 $R /tmp/rd.log $M exec "cd /home/mendel/cw; chmod +x r2-agent; (setsid nohup sh -c \"echo \\\$\\\$ > sup-7101.pid; while true; do python3 worker.py --engine edgetpu --models state/library --port 7101 >> w_tpu.log 2>&1; sleep 1; done\" > /dev/null 2>&1 < /dev/null &); (setsid nohup ./r2-agent serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json --board coral-mini --worker tpu=127.0.0.1:7101 > agent.log 2>&1 < /dev/null &); sleep 2; ls -la r2-agent worker.py; cat state/worker-7101.pid"; tr "\r" "\n" < /tmp/rd.log | grep -v "^$" | tail -4' ;;
  esac
done
