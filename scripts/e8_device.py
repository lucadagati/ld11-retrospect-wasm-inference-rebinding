#!/usr/bin/env python3
"""Drive the ESP32 device-tier client (E8) over its USB serial port: reset it, send the configuration line (the WiFi
password is read from stdin and never printed or stored), and collect its JSON lines.
usage: e8_device.py PORT OUT.jsonl key=value ...   (keys: host port pin app n rate ps tag; ssid defaults to $R2_WIFI_SSID)"""
import json, os, serial, subprocess, sys, time
port, out = sys.argv[1], sys.argv[2]
kv = dict(a.split("=", 1) for a in sys.argv[3:]); "ssid" in kv or kv.update(ssid=os.environ["R2_WIFI_SSID"])
# on<i>=<shell command>: run (in the background) when call i is reported, e.g. to apply netem in a phase (E8b)
hooks = {int(k[2:]): kv.pop(k) for k in list(kv) if k.startswith("on") and k[2:].isdigit()}
pw = sys.stdin.readline().rstrip("\n")
s = serial.Serial(port, 115200, timeout=0.5)
s.dtr = False; s.rts = True; time.sleep(0.1); s.rts = False
t = time.time()
while time.time() - t < 15:
    l = s.readline().decode("latin1", "replace")
    if l.startswith("R2DEV READY"): break
else: sys.exit("no READY from the device")
dev = {k: v for k, v in kv.items() if k != "timeout"}
cfg = "CFG " + ";".join(f"{k}={v}" for k, v in {**dev, "pass": pw}.items()) + "\n"
s.write(cfg.encode()); del cfg, pw
meta, n = None, 0
with open(out, "a") as f:
    t = time.time()
    while time.time() - t < float(kv.get("timeout", 600)):
        l = s.readline().decode("latin1", "replace").strip()
        if not l: continue
        if l.startswith("R2DEV CFG") or l.startswith("R2DEV ERROR"): print(l, file=sys.stderr)
        if l.startswith("R2DEV ERROR"): sys.exit(1)
        if l.startswith("R2DEV BEGIN"): meta = json.loads(l[len("R2DEV BEGIN "):]); print(json.dumps(meta), file=sys.stderr); continue
        if l.startswith("R2DEV DONE"): break
        if l.startswith("{") and meta is not None:
            r = json.loads(l)
            if r.get("i") in hooks:
                subprocess.Popen(hooks.pop(r["i"]), shell=True); r["hook"] = 1
            r.update({"client": "esp32", "tag": meta["tag"], "app": kv.get("app"), "host": kv.get("host"), "rate": float(kv.get("rate", 10)), "ip": meta.get("ip")})
            r.setdefault("mode", meta.get("mode", "call"))
            if n == 0: r.update({k: meta[k] for k in ("join_us", "tcp_us", "handshake_us", "cipher", "heap_free", "cpu_mhz") if k in meta})
            f.write(json.dumps(r) + "\n"); n += 1
print("calls", n, file=sys.stderr)
