#!/usr/bin/env python3
"""Test vectors for the board audit (run on the server: pure Python, slow for mlp512).
Usage: make_vectors.py N model.r2q ...  ->  vec/<name>_in.bin, vec/<name>_exp.bin (int8, N x in / N x out)
The reference is checked first against the TFLite vectors shipped with LD11 (<name>.vec.json)."""
import json, os, random, struct, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import r2fpga as R
N = int(sys.argv[1]); os.makedirs("vec", exist_ok=True)
for m in sys.argv[2:]:
    name = os.path.basename(m)[:-4]; L = R.load_r2q(m)
    vj = m[:-4] + ".vec.json"
    if os.path.exists(vj):
        v = json.load(open(vj)); ok = sum(R.ref_infer(L, t["x"]) == t["y"] for t in v)
        assert ok == len(v), "%s: reference differs from TFLite" % name
        print(name, "reference == TFLite on", len(v), "vectors")
    rnd = random.Random(2026); xi, ye = bytearray(), bytearray()
    for k in range(N):
        x = [rnd.randint(-128, 127) for _ in range(L[0].inn)]
        xi += struct.pack("<%db" % len(x), *x); ye += struct.pack("<%db" % L[-1].out, *R.ref_infer(L, x))
    open("vec/%s_in.bin" % name, "wb").write(xi); open("vec/%s_exp.bin" % name, "wb").write(ye)
    print(name, N, "vectors")
