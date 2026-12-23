#!/bin/bash
# Pre-registered campaigns in the agreed order (PREREG.md): E5 accel, then E2 crowd4, then E4 real vs emulated impairment.
cd "$(dirname "$0")"
./run_accel.sh && ./run_crowd4.sh && ./run_netem.sh
echo done > ../.run/v3_queue.done
