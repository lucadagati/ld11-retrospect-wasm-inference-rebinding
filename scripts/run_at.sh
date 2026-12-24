#!/bin/bash
# run_at.sh "<date -d time>|now" <command...>: wait for the time, then for the boards to be free of E8
# (.run/e8.running, written by run_e8.sh on the Mac mini), then run the command.
cd "$(dirname "$0")/.."
at=$1; shift
if [ "$at" != now ]; then t=$(date -d "$at" +%s); while [ "$(date +%s)" -lt "$t" ]; do sleep 30; done; fi
while [ -e .run/e8.running ]; do sleep 60; done
touch .run/boards.e3; "$@"; rc=$?; rm -f .run/boards.e3; exit $rc
