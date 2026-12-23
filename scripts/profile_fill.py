#!/usr/bin/env python3
"""Re-measure the (node, binding, model) profiles that profile-all logged as 'connection timed out' (controller to board
connection over the VPN relay, before the retry in Ctl::connect), with the same request and the same JSON fields as
profile-all, appended to the same file. Rows already present are skipped, so it can be re-run.
usage: profile_fill.py PROFILE.jsonl PROFILE_LOG [N]     (run from r2/ on the controller)"""
import json, re, subprocess, sys
pf, log = sys.argv[1], sys.argv[2]; n = sys.argv[3] if len(sys.argv) > 3 else "300"
C = ["target/release/r2-ctl", "--state", ".run/ctl"]
isa = {d["name"]: d["enrolled"]["caps"]["isa"] for d in json.load(open(".run/ctl/inventory.json")) if d.get("enrolled")}
have = {(r["node"], r["backend"], r["model"]) for r in map(json.loads, open(pf))}
todo = [m.groups() for m in (re.match(r"^(\S+) (\S+) (\S+): connection timed out$", l.strip()) for l in open(log)) if m]
with open(pf, "a") as out:
    for node, be, w in todo:
        if (node, be, w) in have: continue
        o = subprocess.run(C + ["profile", node, "--app", "packall", "--model", w, "--backend", be, "--n", n], capture_output=True, text=True, timeout=1800)
        g = {k: float(v) for k, v in re.findall(r"(\w+): ([0-9.eE+-]+)", o.stdout)}
        if "p50_us" not in g:
            print(node, be, w, "failed:", (o.stdout + o.stderr).strip()[-200:], file=sys.stderr, flush=True); continue
        row = {"backend": be, "isa": isa[node], "max_diff": int(g["max_diff_vs_r2q"]), "mean_us": g["mean_us"], "mismatch_frac": g["mismatch_frac"],
               "model": w, "n": int(g["n"]), "node": node, "p50_us": g["p50_us"], "p99_us": g["p99_us"], "svc_p50_us": g["svc_p50_us"]}
        out.write(json.dumps(row, separators=(",", ":")) + "\n"); out.flush(); print(json.dumps(row), file=sys.stderr, flush=True)
