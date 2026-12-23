#!/usr/bin/env python3
"""Compare resp.hex (simulation) with <prefix>.exp; bytes flagged in <prefix>.mask (cycle counters) are skipped."""
import sys
exp = open(sys.argv[1] + ".exp", "rb").read(); mask = open(sys.argv[1] + ".mask", "rb").read()
got = bytes(int(l, 16) for l in open("resp.hex") if l.strip())
if len(got) != len(exp):
    sys.exit("FAIL: %d bytes received, %d expected" % (len(got), len(exp)))
bad = [i for i in range(len(exp)) if not mask[i] and exp[i] != got[i]]
print("OK, bit-exact" if not bad else "FAIL at bytes %s" % bad[:20], "(%d bytes)" % len(exp))
sys.exit(1 if bad else 0)
