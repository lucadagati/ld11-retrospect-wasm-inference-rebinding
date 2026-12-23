#!/bin/bash
# After the first queue (E5, E2, E4): E5 re-run unchanged (PREREG D5: lost row file). E5b is not run (D5 design check).
cd "$(dirname "$0")"
while [ ! -f ../.run/v3_queue.done ]; do sleep 60; done
./run_accel.sh
echo done > ../.run/v3_queue2.done
