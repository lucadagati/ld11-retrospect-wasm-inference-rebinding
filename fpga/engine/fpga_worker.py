#!/usr/bin/env python3
"""NN worker for the LD11 FPGA engine, wire-compatible with r2/tools/worker.py (WorkerBackend "worker:<host:port>").
Protocol (TCP, little endian): req = u32 len | u8 name_len | name | int8 input ; resp = u32 len | u8 status | u64 service_us | int8 output
- one request at a time (the engine is serial); the model is loaded at first use (or --preload) and kept until another
  model is requested (reload over the UART, see "load_s" in the log);
- service_us = engine compute time from its cycle counter (cycles / clock: 50 MHz, or 48 MHz with mlp_ld11_6m), without the UART transfer;
- name_len = 0 is a status query: output = ASCII "<loaded model or -> <last load time in us>", service_us = 0;
- status 1 + message for unknown models or models that do not fit (weights > 20480 B per lane, > 2048 channels, > 4 layers).
Usage: fpga_worker.py --models DIR [--port 7103] [--dev DEV] [--preload mlp256] [--bind 0.0.0.0] [--baud 6000000 --mhz 48]"""
import argparse, os, socket, struct, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import r2fpga as R
ap = argparse.ArgumentParser()
ap.add_argument("--models", required=True); ap.add_argument("--port", type=int, default=7103)
ap.add_argument("--dev", default=R.DEFAULT_DEV); ap.add_argument("--preload", default="")
ap.add_argument("--bind", default="127.0.0.1")
ap.add_argument("--baud", type=int, default=2000000); ap.add_argument("--mhz", type=float, default=50.0)  # 6000000/48 for mlp_ld11_6m
ap.add_argument("--no-evchar", action="store_true")
a = ap.parse_args()
E = R.Engine(a.dev, baud=a.baud, mhz=a.mhz, evchar=not a.no_evchar)
print("engine", E.probe(), "baud", a.baud, "mhz", a.mhz, "evchar", E.evchar, "latency_timer_ms", getattr(E, "latency_ms", None), flush=True)
cache, last_load_us = {}, [0]

def use(name):
    if E.model == name:
        return
    if name not in cache:
        cache[name] = R.load_r2q(os.path.join(a.models, name + ".r2q"))
    dt = E.load(cache[name], name); last_load_us[0] = int(dt * 1e6)
    print("loaded %s in %.2f s" % (name, dt), flush=True)

for n in [x for x in a.preload.split(",") if x]:
    use(n)

def rd(c, n):
    b = b""
    while len(b) < n:
        d = c.recv(n - len(b))
        if not d: raise EOFError
        b += d
    return b

s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind((a.bind, a.port)); s.listen(8)
print("worker ready fpga", a.port, flush=True)
while True:
    c, _ = s.accept(); c.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    try:
        while True:
            n = struct.unpack("<I", rd(c, 4))[0]
            r = rd(c, n); nl = r[0]; name = r[1:1 + nl].decode(); x = r[1 + nl:]
            try:
                if nl == 0:
                    resp = b"\0" + struct.pack("<Q", 0) + ("%s %d" % (E.model or "-", last_load_us[0])).encode()
                else:
                    use(name)
                    if len(x) != E.in0: raise ValueError("input len %d != %d" % (len(x), E.in0))
                    y, cyc = E.infer(struct.unpack("<%db" % len(x), x))
                    resp = b"\0" + struct.pack("<Q", int(round(cyc / E.mhz))) + struct.pack("<%db" % len(y), *y)
            except Exception as e:
                resp = b"\1" + struct.pack("<Q", 0) + str(e).encode()
            c.sendall(struct.pack("<I", len(resp)) + resp)
    except (EOFError, ConnectionError):
        c.close()
