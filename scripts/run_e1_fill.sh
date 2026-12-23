#!/bin/bash
# E1 completion (PREREG deviation D4): re-measure the VF2 rows lost to controller connection timeouts, then the
# open-loop profiles of the VF2 engines that were missing, into a side file merged without duplicates.
cd "$(dirname "$0")/.."
C="target/release/r2-ctl --state .run/ctl"; D=${OUT:-data/v3}
scripts/wifi_probe.sh v3_e1fill 2 raspi visionfive2 & WP=$!
[ -e $D/profile.jsonl.pre_fill ] || cp $D/profile.jsonl $D/profile.jsonl.pre_fill
python3 scripts/profile_fill.py $D/profile.jsonl .run/e1_profile.log 300 > .run/e1_fill.log 2>&1
grep '"node":"vf2"' $D/profile.jsonl > $D/profile_vf2.jsonl
: > $D/profile_open_vf2.jsonl; $C profile-open --profile $D/profile_vf2.jsonl --out $D/profile_open_vf2.jsonl > .run/e1_open_vf2.log 2>&1
[ -e $D/profile_open.jsonl.pre_fill ] || cp $D/profile_open.jsonl $D/profile_open.jsonl.pre_fill
python3 - $D <<'PY'
import json, sys
d = sys.argv[1]; key = lambda r: (r["node"], r["backend"], r["model"])
have = {key(json.loads(l)) for l in open(f"{d}/profile_open.jsonl")}
new = [l for l in open(f"{d}/profile_open_vf2.jsonl") if key(json.loads(l)) not in have]
open(f"{d}/profile_open.jsonl", "a").writelines(new); print("open-loop rows added:", len(new))
PY
kill $WP; echo done > .run/e1fill.done
