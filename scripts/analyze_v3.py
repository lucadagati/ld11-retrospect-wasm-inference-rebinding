#!/usr/bin/env python3
"""Pre-registered analysis of the follow-up campaigns (PREREG.md, data/v3) -> paper/generated/v3.tex (macros \\v...).

Written before the runs. A campaign is analysed only once it has finished (its .run/<name>.done marker exists),
so that no hypothesis is tested on a partial file. Hypotheses:
  H1 crowd4: ours > least-loaded, one-sided Wilcoxon (greater), alpha 0.025; secondary ours vs local; Holm over both.
  H2 accel: ours vs least-loaded and vs greedy, two-sided Wilcoxon, Holm, alpha 0.05.
  H3 accel: |pred_p99 - p99| / p99 smaller on vf2:fpga than on coral:tpu, one-sided Mann-Whitney, alpha 0.05.
  H4 real vs emulated impairment: estimation only (break-even delays, per-point differences, fault-window p99).
  E3 repetitions: mean/sd of the share per family and policy across slots, agreement of per-function outcomes."""
import json, os, collections
import numpy as np
from scipy import stats

R = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
D = os.environ.get("R2_V3_DIR") or os.path.join(R, "data", "v3"); RUN = os.environ.get("R2_RUN_DIR") or os.path.join(R, ".run")  # overrides only for testing
P = os.environ.get("PAPER_DIR") or next((d for d in (os.path.join(R, "paper"), os.path.join(R, "..", "paper")) if os.path.isdir(d)), os.path.join(R, "paper"))
GEN = os.path.join(P, "generated"); os.makedirs(GEN, exist_ok=True)
macros = {}
def M(name, val, fmt="{:.1f}"): macros["v" + name] = fmt.format(val) if not isinstance(val, str) else val
def done(tag): return os.path.exists(os.path.join(RUN, tag + ".done"))
def load(f):
    p = os.path.join(D, f)
    return [json.loads(l) for l in open(p)] if os.path.exists(p) else []

def share(rows):
    """policy -> scenario -> share of functions meeting their p99 objective"""
    by = collections.defaultdict(lambda: collections.defaultdict(list))
    for r in rows: by[r["policy"]][r["scenario"]].append(r["p99_met"])
    return {p: {s: float(np.mean(v)) for s, v in d.items()} for p, d in by.items()}

def paired(fr, a, b, alternative):
    sc = sorted(set(fr[a]) & set(fr[b])); d = np.array([fr[a][s] - fr[b][s] for s in sc])
    p = float(stats.wilcoxon(d, alternative=alternative).pvalue) if np.any(d != 0) else 1.0
    return d, p, len(sc)

def holm(pv):
    order = sorted(pv, key=lambda k: pv[k]); run = 0.0; out = {}
    for i, k in enumerate(order):
        run = max(run, min(1.0, (len(order) - i) * pv[k])); out[k] = run
    return out

TG = {"least-loaded": "LL", "local": "Local", "greedy": "Greedy", "ours": "Ours"}

# ---------------------------------------------------------------- H1 crowd4
if done("crowd4"):
    fr = share(load("place_crowd4.jsonl")); pv = {}
    for b, alt in (("least-loaded", "greater"), ("local", "greater")):
        d, p, n = paired(fr, "ours", b, alt); pv[b] = p
        M(f"CrowdD{TG[b]}", 100 * d.mean(), "{:+.1f}"); M(f"CrowdWin{TG[b]}", int((d > 0).sum()), "{:d}"); M(f"CrowdLoss{TG[b]}", int((d < 0).sum()), "{:d}")
        M(f"CrowdP{TG[b]}", p, "{:.3f}"); M("CrowdScen", n, "{:d}")
    for b, h in holm(pv).items(): M(f"CrowdH{TG[b]}", h, "{:.3f}")
    for p in ("ours", "least-loaded", "local"): M(f"Crowd{TG[p]}Pct", 100 * np.mean(list(fr[p].values())), "{:.1f}")
    M("HOneHolds", "yes" if holm(pv)["least-loaded"] < 0.025 else "no")

# ---------------------------------------------------------------- H2, H3 accel
if done("accel"):
    rows = load("place_accel.jsonl"); fr = share(rows); pv = {}
    for b in ("least-loaded", "greedy"):
        d, p, n = paired(fr, "ours", b, "two-sided"); pv[b] = p
        M(f"AccD{TG[b]}", 100 * d.mean(), "{:+.1f}"); M(f"AccWin{TG[b]}", int((d > 0).sum()), "{:d}"); M(f"AccLoss{TG[b]}", int((d < 0).sum()), "{:d}")
        M(f"AccP{TG[b]}", p, "{:.3f}"); M("AccScen", n, "{:d}")
    for b, h in holm(pv).items(): M(f"AccH{TG[b]}", h, "{:.3f}")
    for p in ("ours", "least-loaded", "greedy", "local"): M(f"Acc{TG[p]}Pct", 100 * np.mean(list(fr[p].values())), "{:.1f}")
    # how often each policy used the FPGA, and how many of those scenarios mixed models on it (residency)
    for p in ("ours", "least-loaded", "greedy"):
        use = [r for r in rows if r["policy"] == p and r["resource"] == "vf2:fpga"]
        M(f"AccFpgaFns{TG[p]}", len(use), "{:d}")
        mix = collections.defaultdict(set)
        for r in use: mix[r["scenario"]].add(r["model"])
        M(f"AccFpgaMixed{TG[p]}", sum(1 for s in mix.values() if len(s) > 1), "{:d}")
    err = {res: [abs(r["pred_p99_ms"] - r["p99_ms"]) / r["p99_ms"] for r in rows
                 if r["policy"] in ("ours", "least-loaded") and r["resource"] == res and r.get("pred_p99_ms") and r["p99_ms"] > 0]
           for res in ("vf2:fpga", "coral:tpu")}
    for res, tag in (("vf2:fpga", "Fpga"), ("coral:tpu", "Tpu")):
        M(f"Err{tag}N", len(err[res]), "{:d}")
        if err[res]: M(f"Err{tag}Med", 100 * float(np.median(err[res])), "{:.0f}")
    if err["vf2:fpga"] and err["coral:tpu"]:
        M("ErrP", float(stats.mannwhitneyu(err["vf2:fpga"], err["coral:tpu"], alternative="less").pvalue), "{:.3f}")

# ---------------------------------------------------------------- H4 real vs emulated impairment
if done("netem"):
    prof = {(r["node"], r["backend"], r["model"]): r for r in load("profile.jsonl") if not r["backend"].startswith("remote")}
    def local_best(home, m): return min(prof[(home, b, m)]["p50_us"] for b in ("r2q", "litert", "tpu", "fpga") if (home, b, m) in prof)
    cx = {mode: load(f"crossover_{mode}.jsonl") for mode in ("emulated", "real")}
    diffs, be = [], {}
    for mode, rows in cx.items():
        cfg = collections.defaultdict(list)
        for r in rows: cfg[(r["home"], r["binding"], r["model"])].append(r)
        for k, rs in cfg.items():
            better = [r["delay_ms"] for r in rs if r["p50_us"] < local_best(k[0], k[2])]
            be[(mode,) + k] = max(better) if better else 0.0
    em = {(r["home"], r["binding"], r["model"], r["delay_ms"]): r for r in cx["emulated"]}
    for r in cx["real"]:
        e = em.get((r["home"], r["binding"], r["model"], r["delay_ms"]))
        if e and r["delay_ms"] > 0: diffs.append((r["p50_us"] - e["p50_us"]) / 1e3)
    keys = sorted({k[1:] for k in be})
    agree = sum(1 for k in keys if be.get(("emulated",) + k) == be.get(("real",) + k))
    M("CrossCfg", len(keys), "{:d}"); M("CrossBeAgree", agree, "{:d}")
    if diffs:
        M("CrossDiffMed", float(np.median(diffs)), "{:+.1f}"); M("CrossDiffLo", float(np.min(diffs)), "{:+.1f}"); M("CrossDiffHi", float(np.max(diffs)), "{:+.1f}")
    for mode in ("emulated", "real"):
        for r in [x for x in load(f"failover_{mode}.jsonl") if x["kind"] == "impair"]:
            win = [s["p99"] for s in r.get("series", []) if r["fail_at"] <= s["s"] < r["heal_at"] and s.get("p99") == s.get("p99") and s.get("p99") is not None]
            tag = {"static-remote": "Remote", "static-local": "Local", "adaptive": "Adaptive"}[r["policy"]] + mode.capitalize()
            M(f"Fail{tag}Attain", 100 * r["attain"], "{:.1f}")
            if win: M(f"Fail{tag}WinPnn", float(np.median(win)), "{:.0f}")

# ---------------------------------------------------------------- E3 repetitions
slots = [s for s in ("morning", "afternoon", "night") if done("reps_" + s)]
if len(slots) == 3:
    for fam, tag in (("mixed", "Mixed"), ("stress", "Stress"), ("cnn-mixed", "CnnMixed"), ("cnn-stress", "CnnStress")):
        per = {s: load(f"rep_{s}_{fam}.jsonl") for s in slots}
        for p in ("ours", "least-loaded", "local", "greedy"):
            v = [100 * np.mean([r["p99_met"] for r in per[s] if r["policy"] == p]) for s in slots]
            M(f"Rep{tag}{TG[p]}Mean", float(np.mean(v)), "{:.1f}"); M(f"Rep{tag}{TG[p]}Sd", float(np.std(v, ddof=1)), "{:.1f}")
        out = collections.defaultdict(list)
        for s in slots:
            for r in per[s]: out[(r["policy"], r["scenario"], r["app"])].append(r["p99_met"])
        full = [v for v in out.values() if len(v) == 3]
        M(f"Rep{tag}Agree", 100 * sum(1 for v in full if len(set(v)) == 1) / max(1, len(full)), "{:.0f}")

with open(os.path.join(GEN, "v3.tex"), "w") as f:
    f.write("% generated by r2/scripts/analyze_v3.py (pre-registered analysis, PREREG.md)\n")
    for k in sorted(macros): f.write("\\newcommand{\\%s}{%s}\n" % (k, macros[k]))
print(len(macros), "macros;", "campaigns analysed:", [t for t in ("crowd4", "accel", "netem") if done(t)], "reps slots:", slots)
