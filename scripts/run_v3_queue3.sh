#!/bin/bash
# After the E5 re-run (v3_queue2.done): E8 preparation on the boards (new agents and controller, device in the peer
# list, E8 functions), then the E3 night slot. The morning and afternoon slots follow on later days (run_at.sh).
cd "$(dirname "$0")/.."
while [ ! -e .run/v3_queue2.done ]; do sleep 60; done
scripts/e8_prepare.sh > .run/e8_prepare.log 2>&1; echo "e8_prepare exit $?"
scripts/run_at.sh now scripts/run_reps2.sh night
echo done > .run/v3_queue3.done
