#!/usr/bin/env python3
"""Bit-exactness audit and timing of the LD11 engine on the board (pure Python).
Usage: audit.py model.r2q ... [--dev DEV] [--n N] [--baud 6000000 --mhz 48] [--no-evchar]   (vectors from make_vectors.py in vec/)
Prints per model: load time, exact outputs, engine cycles (= compute time) and host round trip."""
import argparse, json, os, struct, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import r2fpga as R
ap = argparse.ArgumentParser(); ap.add_argument("models", nargs="+")
ap.add_argument("--dev", default=R.DEFAULT_DEV); ap.add_argument("--n", type=int, default=0)
ap.add_argument("--out", default="audit_results.txt")
ap.add_argument("--baud", type=int, default=2000000); ap.add_argument("--mhz", type=float, default=50.0)
ap.add_argument("--no-evchar", action="store_true")
a = ap.parse_args()
E = R.Engine(a.dev, baud=a.baud, mhz=a.mhz, evchar=not a.no_evchar); cap = E.probe()
print("engine:", cap, "baud", a.baud, "mhz", a.mhz, "evchar", E.evchar)
rep, js = [], {}
for m in a.models:
    name = os.path.basename(m)[:-4]; L = R.load_r2q(m)
    xi = open("vec/%s_in.bin" % name, "rb").read(); ye = open("vec/%s_exp.bin" % name, "rb").read()
    nin, nout = L[0].inn, L[-1].out; N = len(xi) // nin if not a.n else a.n
    tl = E.load(L, name)
    ok, cyc, rtt = 0, [], []
    for k in range(N):
        x = struct.unpack("<%db" % nin, xi[k * nin:(k + 1) * nin])
        t = time.perf_counter(); y, c = E.infer(x); rtt.append(time.perf_counter() - t)
        ok += y == list(struct.unpack("<%db" % nout, ye[k * nout:(k + 1) * nout])); cyc.append(c)
    rs = sorted(rtt); p = lambda q: rs[min(len(rs) - 1, int(q * len(rs)))] * 1e6
    line = ("%s: load %.2f s, exact %d/%d, cycles %d-%d (%.1f us at %g MHz), host round trip p50 %.0f us p99 %.0f us"
            % (name, tl, ok, N, min(cyc), max(cyc), min(cyc) / a.mhz, a.mhz, p(0.5), p(0.99)))
    print(line); rep.append(line)
    js[name] = dict(n=N, exact=ok, load_s=tl, cycles=min(cyc), cycles_max=max(cyc), rtt_p50_us=p(0.5), rtt_p99_us=p(0.99),
                    weights=sum(l.inn * l.out for l in L), lane_bytes=R.plan(L)[2])
json.dump(dict(date=time.strftime("%Y-%m-%d %H:%M"), engine=cap, mhz=a.mhz, baud=a.baud, evchar=E.evchar, models=js), open("audit_results.json", "w"), indent=1)
open(a.out, "a").write(time.strftime("%Y-%m-%d %H:%M ") + R.DEFAULT_DEV + "\n" + "\n".join(rep) + "\n")
