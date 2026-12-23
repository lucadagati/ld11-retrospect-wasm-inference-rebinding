#!/bin/bash
# smoke check of the testbed without touching the published data files
OUT=data/smoke_$(date +%Y%m%d) exec "$(dirname "$0")/run_quick.sh"
