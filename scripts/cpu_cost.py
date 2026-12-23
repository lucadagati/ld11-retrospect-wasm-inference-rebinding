#!/usr/bin/env python3
"""System-wide CPU time per request (a proxy for energy, no power meter available) for local vs remote bindings.
Busy CPU time of the home and of the serving board is read from /proc/stat over ssh before/after a fixed-rate run; an idle window gives the baseline."""
import json, subprocess, sys, time
CTL = ["target/release/r2-ctl", "--state", ".run/ctl"]
W = "guests/wasm/g-nn.wasm"
def ctl(*a):
    r = subprocess.run(CTL + list(a), capture_output=True, text=True, timeout=300); return r.stdout + r.stderr
def busy(host):
    o = subprocess.run(["ssh", host, "head -1 /proc/stat"], capture_output=True, text=True, timeout=30).stdout.split()[1:]
    v = list(map(int, o)); idle = v[3] + v[4]; return (sum(v) - idle) / 100.0  # seconds (USER_HZ=100)
def window(hosts, fn):
    b0 = {h: busy(h) for h in hosts}; t0 = time.time(); out = fn(); dt = time.time() - t0
    return {h: busy(h) - b0[h] for h in hosts}, dt, out
rows = []
cases = [("vf2", "mlp2048", 20, ["local:r2q", "remote:rpi4:litert", "remote:rpi4:r2q"]),
         ("vf2", "cnn64", 10, ["local:r2q", "remote:rpi4:litert"]),
         ("rpi4", "mlp2048", 40, ["local:litert", "local:r2q"]),
         ("rpi4", "cnn64", 40, ["local:litert", "local:r2q"])]
for rep in range(3):
    for home, model, rate, binds in cases:
        app = f"cpu-{home}-{model}"
        for b in binds:
            peer = b.split(":")[1] if b.startswith("remote") else None
            hosts = [home] + ([peer] if peer else [])
            ctl("deploy", home, "--app", app, "--wasm", W, "--models", model, "--binding", b, "--seq", str(int(time.time() * 1000)))
            idle, dt_i, _ = window(hosts, lambda: time.sleep(10))
            run, dt, o = window(hosts, lambda: ctl("run", home, "--app", app, "--rate", str(rate), "--dur", "20", "--warm", "0", "--conc", "2"))
            n = int(o.split("ok=")[1].split()[0]) if "ok=" in o else 0
            extra = {h: run[h] - idle[h] * dt / dt_i for h in hosts}
            rows.append({"rep": rep, "home": home, "model": model, "binding": b, "rate_hz": rate, "requests": n, "cpu_s_home": extra[home], "cpu_s_peer": extra.get(peer, 0.0) if peer else 0.0,
                         "cpu_ms_per_req_total": 1000 * sum(extra.values()) / max(n, 1)})
            print(rows[-1], flush=True)
open("data/cpu_cost.jsonl", "w").write("".join(json.dumps(r) + "\n" for r in rows))
