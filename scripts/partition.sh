#!/bin/bash
# Real outage of a peer, run on the fog node (the Mac mini that hosts the Coral relay and the FPGA).
# The controller calls it through R2_PARTITION (see exp.rs `partition`), e.g.
#   R2_PARTITION="ssh <fog> /path/to/r2/scripts/partition.sh" r2-ctl exp-failover --kind partition ...
# usage: partition.sh <coral|rpi4|vf2> <down|up>
# Board SSH aliases (override with env): R2_SSH_RPI4=raspi, R2_SSH_VF2=visionfive2.
set -uo pipefail
cd "$(dirname "$0")/.."
peer=${1:?peer}; op=${2:?down|up}
RPI4=${R2_SSH_RPI4:-raspi}; VF2=${R2_SSH_VF2:-visionfive2}
CORAL_USB=${R2_CORAL_USB:-192.168.100.2}
start_agent() { # host board [worker]
  ssh -o ConnectTimeout=8 "$1" "cd ~/r2 && (setsid nohup ./r2-agent serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json --board $2 ${3:+--worker $3} > agent.log 2>&1 < /dev/null &)"
}
case $peer:$op in
  coral:down) pkill -f "relay.py 7700" ;;
  coral:up)   (nohup python3 tools/relay.py 7700 "$CORAL_USB" 7000 > /tmp/relay-7700.log 2>&1 &) ;;
  rpi4:down)  ssh -o ConnectTimeout=8 "$RPI4" 'pkill -x r2-agent' ;;
  rpi4:up)    start_agent "$RPI4" rpi4 litert=127.0.0.1:7102 ;;
  vf2:down)   ssh -o ConnectTimeout=8 "$VF2" 'pkill -x r2-agent' ;;
  vf2:up)     start_agent "$VF2" vf2 fpga=127.0.0.1:7103 ;;
  *) echo "unknown $peer $op" >&2; exit 2 ;;
esac
true
