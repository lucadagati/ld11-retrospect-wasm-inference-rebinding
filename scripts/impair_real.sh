#!/bin/bash
# Kernel-level counterpart of the agent impairment, called by the controller through R2_NETEM
# (ctl.rs `set_impair`). Runs on the fog host, which can reach the boards over SSH.
# usage: impair_real.sh <rpi4|vf2> <delay_ms> <jitter_ms> <loss_pct>    (all zero = clear)
# The delay is applied to the board's egress towards its peers only (LAN addresses below, override with
# R2_PEERS_<DEV>), so the control channel to the controller is not impaired.
set -euo pipefail
cd "$(dirname "$0")"
dev=${1:?dev}; d=${2:?}; j=${3:?}; l=${4:?}
case $dev in
  rpi4) host=${R2_SSH_RPI4:-raspi};      peers=${R2_PEERS_RPI4:-192.168.0.149,192.168.0.191} ;;
  vf2)  host=${R2_SSH_VF2:-visionfive2}; peers=${R2_PEERS_VF2:-192.168.0.101,192.168.0.191} ;;
  *) echo "no real impairment for $dev" >&2; exit 2 ;;
esac
if awk "BEGIN{exit !($d==0 && $j==0 && $l==0)}"; then ./netem.sh "$host" clear
else ./netem.sh "$host" apply "$peers" "$d" "$j" "$l"; fi
