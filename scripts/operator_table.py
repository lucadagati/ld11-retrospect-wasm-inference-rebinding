#!/usr/bin/env python3
"""data/operator_demo.txt (kubectl output) -> paper/generated/tab_operator.tex"""
import os
R = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
txt = open(os.path.join(R, "data", "operator_demo.txt")).read().split("## ")
def rows(block):
    out = []
    for l in block.splitlines()[1:]:
        if l.startswith("NAME") or not l.strip() or l.startswith("application"): continue
        p = l.split()
        if len(p) >= 9: out.append(p)
    return out
steps = {}
for b in txt:
    if b.startswith("step 2"): steps["add"] = rows(b)
    if b.startswith("step 3"): steps["del"] = rows(b)
def tex(r): return " & ".join([r[0], r[2].replace("mlp", "w"), r[3], r[4], r[6].replace("remote:", "$\\to$ ").replace(":", "/").replace("r2q", "kernel"), "%.0f" % float(r[7]), ("%.0f" % float(r[8])) if float(r[8]) > 0 else "--"])
with open(os.path.join(os.environ.get("PAPER_DIR") or next((d for d in (os.path.join(R, "paper"), os.path.join(R, "..", "paper")) if os.path.isdir(d)), os.path.join(R, "paper")), "generated", "tab_operator.tex"), "w") as f:
    f.write("\\begin{tabular}{@{}llrrlrr@{}}\\toprule\nFunction & Width & Hz & SLO & Binding & Pred. & Obs.\\\\\\midrule\n")
    f.write("\\multicolumn{7}{@{}l}{\\emph{after adding the heavy stream vib-vf2}}\\\\\n")
    for r in steps["add"]: f.write(tex(r) + "\\\\\n")
    f.write("\\midrule\\multicolumn{7}{@{}l}{\\emph{after deleting anomaly-coral}}\\\\\n")
    for r in steps["del"]: f.write(tex(r) + "\\\\\n")
    f.write("\\bottomrule\\end{tabular}\n")
