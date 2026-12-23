#!/usr/bin/env python3
"""Stimulus for the RTL simulation and its expected response (pure Python).
Usage: make_stim.py <out_prefix> [model.r2q ...]  ->  <prefix>.hex (stim), <prefix>.exp (expected bytes), <prefix>.meta
Without models a synthetic model is used that exercises the corner cases: outputs not a multiple of 16, positive and
negative shifts, large biases, arbitrary zero points, ReLU on and off."""
import random, struct, sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import r2fpga as R

def synth(seed=7):
    rnd = random.Random(seed); dims = [40, 24, 37, 5]; L = []
    for i in range(3):
        l = R.Layer(); l.inn, l.out = dims[i], dims[i + 1]
        l.zin = rnd.randint(-128, 127); l.zout = rnd.randint(-128, 127); l.relu = i < 2
        l.mult = [rnd.randint(1 << 30, (1 << 31) - 1) for _ in range(l.out)]
        l.mult[0] = 0
        l.shift = [rnd.randint(-14, 2) for _ in range(l.out)]
        l.bias = [rnd.randint(-(1 << 20), 1 << 20) for _ in range(l.out)]
        l.bias[-1] = (1 << 31) - 1                      # forces int32 wrap-around in the accumulator
        l.w = tuple(rnd.randint(-128, 127) for _ in range(l.out * l.inn))
        L.append(l)
    return L

out = sys.argv[1]; only = "--only" in sys.argv; models = [m for m in sys.argv[2:] if m != "--only"]
Ls = ([] if only else [("synthetic", synth())]) + [(os.path.basename(m), R.load_r2q(m)) for m in models]
stim, exp, meta = bytearray(b"P"), bytearray(b"K\x02\x10" + struct.pack("<HHH", 20480, 1024, 2048)), []
mask = bytearray(len(exp))
rnd = random.Random(1)
for name, L in Ls:
    for c in R.pack(L, chunk=256):
        stim += c; exp += b"k"; mask += b"\0"
    for t in range(3):
        x = [rnd.randint(-128, 127) for _ in range(L[0].inn)]
        if t == 0: x = [127] * L[0].inn
        stim += b"I" + struct.pack("<%db" % len(x), *x)
        exp += struct.pack("<%db" % L[-1].out, *R.ref_infer(L, x)) + b"\0" * 4
        mask += b"\0" * L[-1].out + b"\1" * 4                                      # cycle counter: not compared
    meta.append("%s in=%d out=%d" % (name, L[0].inn, L[-1].out))
open(out + ".hex", "w").write("\n".join("%02x" % v for v in stim) + "\n")
open(out + ".exp", "wb").write(bytes(exp)); open(out + ".mask", "wb").write(bytes(mask)); open(out + ".meta", "w").write("\n".join(meta) + "\n")
print(len(stim), "stim bytes;", "; ".join(meta))
