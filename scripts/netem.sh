#!/bin/bash
# Real network impairment with tc netem on a board, applied only to traffic towards given peers
# (the control channel to the controller is left untouched). Counterpart of the agent-side
# `Impair` (r2-core/src/proto.rs): same knobs (delay, jitter, loss), but on the kernel path, so loss
# turns into real TCP retransmissions instead of an emulated stall.
#
# usage: netem.sh <host> apply <dst[,dst...]> <delay_ms> <jitter_ms> <loss_pct> [rate e.g. 20mbit]
#        netem.sh <host> clear
#        netem.sh <host> show
# The egress interface is the one `ip route get <dst>` picks on the board (WiFi, cable or tailscale0).
# sudo on the board: passwordless, or set R2_SUDO_PASS_CMD to a command that prints the password
# (fed to `sudo -S` over stdin, never on the command line). SSH options/askpass come from the caller.
set -euo pipefail
host=${1:?host}; op=${2:?apply|clear|show}
pw() { if [ -n "${R2_SUDO_PASS_CMD:-}" ]; then sh -c "$R2_SUDO_PASS_CMD"; else echo; fi; }
rsudo() { pw | ssh -o ConnectTimeout=8 "$host" "sudo -S -p '' sh -c '$1'"; }

case $op in
apply)
  dsts=${3:?dst}; d=${4:?delay_ms}; j=${5:?jitter_ms}; l=${6:?loss_pct}; rate=${7:-}
  first=${dsts%%,*}
  ifc=$(ssh -o ConnectTimeout=8 "$host" "ip route get $first | sed -n 's/.* dev \([^ ]*\).*/\1/p' | head -1")
  [ -n "$ifc" ] || { echo "no route to $first on $host" >&2; exit 1; }
  jit=""; awk "BEGIN{exit !($j>0)}" && jit="${j}ms distribution normal"
  rt=""; [ -n "$rate" ] && rt="rate $rate"
  cmd="tc qdisc del dev $ifc root 2>/dev/null; modprobe sch_netem;
tc qdisc add dev $ifc root handle 1: prio bands 4 &&
tc qdisc add dev $ifc parent 1:4 handle 40: netem delay ${d}ms $jit loss ${l}% $rt"
  for x in ${dsts//,/ }; do
    cmd="$cmd && tc filter add dev $ifc parent 1:0 protocol ip prio 1 u32 match ip dst $x/32 flowid 1:4"
  done
  rsudo "$cmd"
  echo "$host $ifc: netem delay=${d}ms jitter=${j}ms loss=${l}% ${rate:+rate=$rate} -> $dsts"
  ;;
clear)
  rsudo 'for i in $(ls /sys/class/net); do tc qdisc show dev $i | grep -q "netem" && tc qdisc del dev $i root && echo "cleared $i"; done; true'
  ;;
show)
  ssh -o ConnectTimeout=8 "$host" 'for i in $(ls /sys/class/net); do tc qdisc show dev $i | grep -E "qdisc (prio|netem)" | sed "s/^/$i: /"; done; true'
  ;;
*) echo "unknown op $op" >&2; exit 2 ;;
esac
