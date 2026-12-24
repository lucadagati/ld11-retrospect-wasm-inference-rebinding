#!/bin/bash
# E3 remaining slots back to back, as soon as the boards are free of E8 (decision of 2026-12-24, PREREG D9).
cd "$(dirname "$0")/.."
scripts/run_at.sh now scripts/run_reps2.sh morning && scripts/run_at.sh now scripts/run_reps2.sh afternoon
