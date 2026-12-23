#!/bin/bash
# Control-plane path to the VisionFive 2 through the fog host (PREREG D4): the VF2's Tailscale link is relayed (DERP)
# and drops for up to a minute, while the Mac mini has a direct path and shares the LAN with the boards.
# Forwards 127.0.0.1:17000 on the controller to the VF2 agent (192.168.0.149:7000). Only controller <-> agent RPCs
# use it; board-to-board (data-plane) traffic is unchanged. Run under lxc run; restarts itself if ssh drops.
while :; do
  ssh -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=5 -o ServerAliveCountMax=3 -L 127.0.0.1:17000:192.168.0.149:7000 coralmac
  echo "[$(date '+%F %T')] tunnel down, restarting" >&2; sleep 2
done
