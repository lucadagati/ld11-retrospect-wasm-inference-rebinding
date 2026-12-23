#!/usr/bin/env python3
"""Crash-consistency test of the atomic deployment: abort the agent before/after the commit rename, restart, check the state.
usage: crashtest.py DEV TRIALS OUT.jsonl"""
import json, subprocess, sys, time, re
dev, trials, out = sys.argv[1], int(sys.argv[2]), sys.argv[3]
CTL = ["target/release/r2-ctl", "--state", ".run/ctl"]
WASM = "guests/wasm/g-nn.wasm"
def ctl(*a):
    r = subprocess.run(CTL + list(a), capture_output=True, text=True, timeout=180)
    return r.returncode, r.stdout + r.stderr
def start_agent():
    if dev == "rpi4":
        cmd = 'cd ~/r2 && (setsid nohup ./r2-agent serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json --board rpi4 --worker litert=127.0.0.1:7102 > agent.log 2>&1 < /dev/null &)'
        subprocess.run(["ssh", "rpi4", cmd], timeout=60)
    elif dev == "vf2":
        cmd = 'cd ~/r2 && (setsid nohup ./r2-agent serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json --board vf2 --worker fpga=127.0.0.1:7103 > agent.log 2>&1 < /dev/null &)'
        subprocess.run(["ssh", "vf2", cmd], timeout=60)
    elif dev == "coral":
        inner = 'cd /home/mendel/cw; (setsid nohup ./r2-agent serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json --board coral-mini --worker tpu=127.0.0.1:7101 > agent.log 2>&1 < /dev/null &); sleep 1'
        # the Coral is reached over USB networking from the fog host (alias coralmac), with the mdt key
        subprocess.run(["ssh", "coralmac", "ssh -o IdentitiesOnly=yes -i ~/.config/mdt/keys/mdt.key mendel@192.168.100.2 '%s'" % inner], timeout=90, capture_output=True)
    else:
        raise SystemExit("dev")
def info_apps():
    for _ in range(40):
        rc, o = ctl("info", dev)
        if rc == 0 and "apps:" in o:
            m = re.search(r"apps: \[(.*)\]", o)
            return dict((a, int(s)) for a, s in re.findall(r'\("([^"]+)", (\d+)\)', m.group(1)))
        time.sleep(0.5)
    return None
app = "ct" + dev
ctl("deploy", dev, "--app", app, "--wasm", WASM, "--models", "mlp256", "--binding", "local:r2q")
f = open(out, "a")
for i in range(trials):
    fault = ["crash-before", "crash-after"][i % 2]
    before = (info_apps() or {}).get(app)
    new_seq = int(time.time() * 1000) + 100000 + i
    ctl("deploy", dev, "--app", app, "--wasm", WASM, "--models", "mlp256", "--binding", "local:r2q", "--fault", fault, "--seq", str(new_seq))
    time.sleep(0.4)
    start_agent()
    after = (info_apps() or {}).get(app)
    expected = before if fault == "crash-before" else new_seq
    rc2, o2 = ctl("run", dev, "--app", app, "--rate", "50", "--dur", "1", "--warm", "0")
    runs = "ok=" in o2 and "err=0" in o2
    row = {"dev": dev, "trial": i, "fault": fault, "before": before, "new": new_seq, "after": after, "expected": expected, "consistent": after == expected, "app_runs": runs}
    f.write(json.dumps(row) + "\n"); f.flush()
    print(row, flush=True)
