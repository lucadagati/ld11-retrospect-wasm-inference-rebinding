#!/usr/bin/env python3
"""FPGA engine through the agents: local calls on the VisionFive 2 (widths 64-512) and peer calls from the Pi.
usage: profile_fpga.py [OUT.jsonl] [N]    (default data/fpga_agent.jsonl, N = 1000); run from r2/ on the controller."""
import json, re, subprocess, sys, time
out = sys.argv[1] if len(sys.argv) > 1 else "data/fpga_agent.jsonl"; n = sys.argv[2] if len(sys.argv) > 2 else "1000"
C = ["target/release/r2-ctl", "--state", ".run/ctl"]
def ctl(*a):
    r = subprocess.run(C + list(a), capture_output=True, text=True, timeout=600); return r.stdout + r.stderr
ctl("deploy", "vf2", "--app", "fpgaprof", "--binding", "local:fpga", "--models", "mlp64,mlp128,mlp256,mlp512")
ctl("deploy", "rpi4", "--app", "fpgaprof", "--binding", "remote:vf2:fpga", "--models", "mlp64,mlp128,mlp256,mlp512")
cases = [("vf2", "fpga", m) for m in ("mlp64", "mlp128", "mlp256", "mlp512")] + [("vf2", "r2q", m) for m in ("mlp64", "mlp256", "mlp512")] \
      + [("rpi4", "remote:vf2:fpga", m) for m in ("mlp64", "mlp256", "mlp512")]
with open(out, "a") as f:
    for node, be, m in cases:
        o = ctl("profile", node, "--app", "fpgaprof", "--model", m, "--backend", be, "--n", n)
        g = dict((k, float(v)) for k, v in re.findall(r"(\w+): ([0-9.eE+-]+)", o))
        if "p50_us" not in g:
            print(node, be, m, "failed:", o.strip()[-200:], file=sys.stderr); continue
        row = {"date": time.strftime("%Y-%m-%d %H:%M"), "node": node, "backend": be, "model": m, **g}
        f.write(json.dumps(row) + "\n"); f.flush(); print(json.dumps(row))
