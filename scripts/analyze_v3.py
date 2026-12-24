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
# Per-scenario differences are differences of fractions (k/n); floating-point noise would break ties that are exact,
# so scipy would rank them as distinct and skip its tie correction. Round before ranking.
_wilcoxon_raw = stats.wilcoxon
def _wilcoxon_ties(x, *a, **k):
    import numpy as _np
    return _wilcoxon_raw(_np.round(_np.asarray(x, dtype=float), 9), *a, **k)
stats.wilcoxon = _wilcoxon_ties

R = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
D = os.environ.get("R2_V3_DIR") or os.path.join(R, "data", "v3"); RUN = os.environ.get("R2_RUN_DIR") or os.path.join(R, ".run")  # overrides only for testing
P = os.environ.get("PAPER_DIR") or next((d for d in (os.path.join(R, "paper"), os.path.join(R, "..", "paper")) if os.path.isdir(d)), os.path.join(R, "paper"))
GEN = os.path.join(P, "generated"); os.makedirs(GEN, exist_ok=True)
macros = {}
def M(name, val, fmt="{:.1f}"): macros["v" + name] = fmt.format(val) if not isinstance(val, str) else val
def PV(name, p): M(name, "{<}0.001" if p < 0.001 else "{{=}}{:.3f}".format(p))   # p-values with their relation, use as $p\vX$; never 0.000
# a campaign is analysed only when complete: its marker in .run (written by the campaign script at the end), or its
# line in data/v3/COMPLETE (the markers recorded when the data were frozen, so that a clean copy of the repo reproduces)
_FROZEN = {l.split()[0] for l in open(os.path.join(D, "COMPLETE")) if l.strip() and not l.startswith("#")} if os.path.exists(os.path.join(D, "COMPLETE")) else set()
def done(tag): return os.path.exists(os.path.join(RUN, tag + ".done")) or tag in _FROZEN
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
        PV(f"CrowdP{TG[b]}", p); M("CrowdScen", n, "{:d}")
    for b, h in holm(pv).items(): PV(f"CrowdH{TG[b]}", h)
    for p in ("ours", "least-loaded", "local"): M(f"Crowd{TG[p]}Pct", 100 * np.mean(list(fr[p].values())), "{:.1f}")
    M("HOneHolds", "yes" if holm(pv)["least-loaded"] < 0.025 else "no")

# ---------------------------------------------------------------- H2, H3 accel
if done("accel"):
    rows = load("place_accel.jsonl"); fr = share(rows); pv = {}
    for b in ("least-loaded", "greedy"):
        d, p, n = paired(fr, "ours", b, "two-sided"); pv[b] = p
        M(f"AccD{TG[b]}", 100 * d.mean(), "{:+.1f}"); M(f"AccWin{TG[b]}", int((d > 0).sum()), "{:d}"); M(f"AccLoss{TG[b]}", int((d < 0).sum()), "{:d}")
        PV(f"AccP{TG[b]}", p); M("AccScen", n, "{:d}")
    for b, h in holm(pv).items(): PV(f"AccH{TG[b]}", h)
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
        PV("ErrP", float(stats.mannwhitneyu(err["vf2:fpga"], err["coral:tpu"], alternative="less").pvalue))

# ---------------------------------------------------------------- E9: faster FPGA link, accel2 (PREREG D11, H2c/H3c)
D4 = os.environ.get("R2_V4_DIR") or os.path.join(R, "data", "v4")
if done("e9"):
    rows = [json.loads(l) for l in open(os.path.join(D4, "place_accel2.jsonl"))]; fr = share(rows); pv = {}
    for b in ("least-loaded", "greedy"):
        d, p, n = paired(fr, "ours", b, "two-sided"); pv[b] = p
        M(f"NineD{TG[b]}", 100 * d.mean(), "{:+.1f}"); M(f"NineWin{TG[b]}", int((d > 0).sum()), "{:d}"); M(f"NineLoss{TG[b]}", int((d < 0).sum()), "{:d}")
        PV(f"NineP{TG[b]}", p); M("NineScen", n, "{:d}")
    for b, h in holm(pv).items(): PV(f"NineH{TG[b]}", h)
    for p in ("ours", "least-loaded", "greedy", "local"):
        M(f"Nine{TG[p]}Pct", 100 * np.mean(list(fr[p].values())), "{:.1f}")
        M(f"NineFpgaFns{TG[p]}", sum(1 for r in rows if r["policy"] == p and r["resource"] == "vf2:fpga"), "{:d}")
    M("NineFns", sum(1 for r in rows if r["policy"] == "ours"), "{:d}")
    err = {res: [abs(r["pred_p99_ms"] - r["p99_ms"]) / r["p99_ms"] for r in rows
                 if r["policy"] in ("ours", "least-loaded") and r["resource"] == res and r.get("pred_p99_ms") and r["p99_ms"] > 0]
           for res in ("vf2:fpga", "coral:tpu")}
    for res, tag in (("vf2:fpga", "Fpga"), ("coral:tpu", "Tpu")):
        M(f"NineErr{tag}N", len(err[res]), "{:d}")
        if err[res]: M(f"NineErr{tag}Med", 100 * float(np.median(err[res])), "{:.0f}")
    if len(err["vf2:fpga"]) >= 10 and len(err["coral:tpu"]) >= 10:
        PV("NineErrP", float(stats.mannwhitneyu(err["vf2:fpga"], err["coral:tpu"], alternative="less").pvalue))
    else:
        M("NineErrP", "\\text{ not testable}")

# ---------------------------------------------------------------- faster FPGA link and the E9 design check (D11)
# The design check output is written once and complete (plans only); E9 itself did not run (criterion failed).
if os.path.exists(os.path.join(D4, "e9_design.jsonl")):
    W = {"mlp64": "SixtyFour", "mlp128": "OneTwentyEight", "mlp256": "TwoFiftySix", "mlp512": "FiveTwelve"}
    for r in (json.loads(l) for l in open(os.path.join(D4, "fpga_agent.jsonl"))):
        if r["node"] == "vf2" and r["model"] in W:
            tag = {"fpga": "Fpga", "r2q": "Cpu"}[r["backend"]]
            M(f"Fast{tag}{W[r['model']]}", r["p50_us"] / 1e3, "{:.2f}"); M(f"Fast{tag}Pnn{W[r['model']]}", r["p99_us"] / 1e3, "{:.2f}")
    for r in (json.loads(l) for l in open(os.path.join(D4, "profile_open.jsonl"))):
        if r.get("node") == "vf2" and r.get("model") == "mlp512" and r.get("backend") in ("fpga", "r2q"):
            M(f"FastOpen{'Fpga' if r['backend'] == 'fpga' else 'Cpu'}Pnn", r["p99_us"] / 1e3, "{:.2f}")
    dz = [json.loads(l) for l in open(os.path.join(D4, "e9_design.jsonl")) if l.startswith("{")]
    M("FastDesignN", len({r["scenario"] for r in dz}), "{:d}")
    M("FastDesignK", len({r["scenario"] for r in dz if r["policy"] == "ours" and r["resource"] == "vf2:fpga"}), "{:d}")
    for p in ("ours", "least-loaded", "local"):
        M(f"FastDesignFns{TG[p]}", sum(1 for r in dz if r["policy"] == p and r["resource"] == "vf2:fpga"), "{:d}")
    M("FastDesignMlp", sum(1 for r in dz if r["policy"] == "ours" and r["model"].startswith("mlp")), "{:d}")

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
            be[(mode,) + k] = max(better) if better else None   # None: the remote engine never wins, even at 0 ms
    em = {(r["home"], r["binding"], r["model"], r["delay_ms"]): r for r in cx["emulated"]}
    for r in cx["real"]:
        e = em.get((r["home"], r["binding"], r["model"], r["delay_ms"]))
        if e and r["delay_ms"] > 0: diffs.append((r["p50_us"] - e["p50_us"]) / 1e3)
    keys = sorted({k[1:] for k in be})
    agree = sum(1 for k in keys if be.get(("emulated",) + k) == be.get(("real",) + k))
    M("CrossCfg", len(keys), "{:d}"); M("CrossBeAgree", agree, "{:d}")
    # configurations whose break-even lies strictly inside the grid in either mode (not "never" and not "always")
    gmax = max(r["delay_ms"] for r in cx["emulated"])
    wins = [k for k in keys if any(be.get((m,) + k) is not None for m in ("emulated", "real"))]
    M("CrossWins", len(wins), "{:d}"); M("CrossWinsAgree", sum(1 for k in wins if be.get(("emulated",) + k) == be.get(("real",) + k)), "{:d}")
    M("CrossZeroOnly", sum(1 for k in wins if be.get(("emulated",) + k) == 0.0 and be.get(("real",) + k) == 0.0), "{:d}")
    M("CrossInner", sum(1 for k in wins if any(0.0 < (be.get((m,) + k) or 0.0) < gmax for m in ("emulated", "real"))), "{:d}")
    M("CrossNever", len(keys) - len(wins), "{:d}")
    M("CrossDiffN", len(diffs), "{:d}")
    M("CrossPoints", len(cx["emulated"]), "{:d}"); M("CrossMissing", len(cx["emulated"]) - len(cx["real"]), "{:d}")   # points without a result (call errors)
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
REPS = {}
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
        REPS[tag] = (per, full)
    gaps = [float(macros[f"vRep{t}OursMean"]) - float(macros[f"vRep{t}LLMean"]) for t in ("Mixed", "Stress", "CnnMixed", "CnnStress")]
    M("RepGapMin", min(gaps), "{:.0f}"); M("RepGapMax", max(gaps), "{:.0f}")
    ag = [int(macros[f"vRep{t}Agree"]) for t in ("Mixed", "Stress", "CnnMixed", "CnnStress")]
    M("RepAgreeMin", min(ag), "{:d}"); M("RepAgreeMax", max(ag), "{:d}")
    # table: mean +- SD over the three repetitions, and per-function agreement
    fams = [("Mixed", "MLP-M"), ("Stress", "MLP-S"), ("CnnMixed", "CNN-M"), ("CnnStress", "CNN-S")]
    rowsT = []
    for p, name in (("ours", "Planner"), ("least-loaded", "Load-aware heuristic"), ("local", "Always local"), ("greedy", "Fastest idle engine")):
        cells = [f"{macros[f'vRep{t}{TG[p]}Mean']} $\\pm$ {macros[f'vRep{t}{TG[p]}Sd']}" for t, _ in fams]
        rowsT.append(name + " & " + " & ".join(cells) + "\\\\")
    with open(os.path.join(GEN, "tab_reps_v3.tex"), "w") as f:
        f.write("\\begin{tabular}{@{}lrrrr@{}}\\toprule\n & " + " & ".join(n for _, n in fams) + "\\\\\\midrule\n")
        # paired per-scenario difference planner - heuristic over the three runs, with a percentile bootstrap interval
        dcells = []
        for fam, (t, _) in zip(("mixed", "stress", "cnn-mixed", "cnn-stress"), fams):
            ps = collections.defaultdict(list)   # unit = scenario: average its three runs (n = 10)
            for sl in slots:
                fr = share(load(f"rep_{sl}_{fam}.jsonl"))
                for k in sorted(set(fr["ours"]) & set(fr["least-loaded"])): ps[k].append(fr["ours"][k] - fr["least-loaded"][k])
            d = 100 * np.array([np.mean(v) for _, v in sorted(ps.items())]); rng = np.random.default_rng(0); bs = [rng.choice(d, len(d)).mean() for _ in range(2000)]
            dcells.append("%+.1f {\\scriptsize [%+.0f, %+.0f]}" % (d.mean(), np.percentile(bs, 2.5), np.percentile(bs, 97.5)))
        f.write("\n".join(rowsT) + "\n\\midrule Planner $-$ heuristic & " + " & ".join(dcells) + "\\\\\n")
        f.write("Agreement (\\%) & " + " & ".join(macros[f"vRep{t}Agree"] for t, _ in fams) + "\\\\\n\\bottomrule\\end{tabular}\n")

# ---------------------------------------------------------------- E8 device tier (PREREG D6, characterisation)
def loadsafe(f):
    p = os.path.join(D, f); out = []
    if os.path.exists(p):
        for l in open(p):
            try: out.append(json.loads(l))
            except ValueError: pass   # a malformed row (D7) is skipped, not repaired
    return out
def pq(v, q): return float(np.percentile(v, q)) if len(v) else float("nan")
aud = load("esp32_audit.jsonl")
if aud:
    M("DevAuditVec", sum(r["n"] for r in aud if r["weights"] == "flash"), "{:d}")
    M("DevAuditMismatch", sum(r["mismatch"] for r in aud), "{:d}")
    for r in aud:
        k = r["model"].replace("mlp", "Mlp").replace("64", "Sixtyfour").replace("128", "Onetwentyeight").replace("256", "Twofiftysix").replace("512", "Fivetwelve")
        w = "Ram" if r["weights"] == "ram" else "Flash"
        M(f"Dev{k}{w}Pfifty", r["p50_us"] / 1e3, "{:.2f}"); M(f"Dev{k}{w}Pnn", r["p99_us"] / 1e3, "{:.2f}")
if done("e8"):
    rows = loadsafe("e8_device.jsonl"); MT = {}
    for r in rows:
        if "e2e_us" in r and "tag" in r: MT.setdefault(r["tag"], []).append(r)
    for tag, rs in MT.items():
        e = [r["e2e_us"] / 1e3 for r in rs]; sv = [r["service_us"] / 1e3 for r in rs]
        k = "".join(w.capitalize() for w in tag.replace("e8a_", "").replace("512", "fivetwelve").replace("64", "sixtyfour").replace("4", "four").replace("2", "two").split("_"))
        M(f"Dev{k}N", len(rs), "{:d}"); M(f"Dev{k}Pfifty", pq(e, 50), "{:.1f}"); M(f"Dev{k}Pnn", pq(e, 99), "{:.1f}")
        M(f"Dev{k}Svc", pq(sv, 50), "{:.2f}"); M(f"Dev{k}Air", pq([a - b for a, b in zip(e, sv)], 50), "{:.1f}")
    # E8b: the rule of the controller (e8b_rebind2, D10) is reported; the first version (e8b_rebind) is kept for the record
    hs = [r for r in rows if "handshake_us" in r and r.get("tag", "").startswith("e8")]
    if hs:
        M("DevHandshake", pq([r["handshake_us"] for r in hs], 50) / 1e6, "{:.2f}"); M("DevJoin", pq([r["join_us"] for r in hs], 50) / 1e6, "{:.1f}")
        M("DevSessions", len(hs), "{:d}")
    rb1 = [r for r in rows if r.get("tag") == "e8b_rebind" and "binding" in r]
    if rb1:
        L1 = (1 + max(r["i"] for r in rb1)) // 4
        M("DevRebOldMetB", 100 * np.mean([r["met"] for r in rb1 if L1 <= r["i"] < 2 * L1]), "{:.1f}")
        M("DevRebOldLocal", 100 * np.mean([r["binding"] == "local" for r in rb1]), "{:.0f}")
    rb = [r for r in rows if r.get("tag") == "e8b_rebind2" and "binding" in r] or rb1
    if rb:
        M("DevRebSwitches", sum(r.get("switched", 0) for r in rb), "{:d}"); M("DevRebBursts", sum(1 for r in rb if r.get("burst")), "{:d}")
        M("DevRebMet", 100 * np.mean([r["met"] for r in rb]), "{:.1f}")
        n = 1 + max(r["i"] for r in rb); L = n // 4
        for ph in range(4):
            seg = [r for r in rb if ph * L <= r["i"] < (ph + 1) * L]
            M(f"DevRebPh{'ABCD'[ph]}Met", 100 * np.mean([r["met"] for r in seg]), "{:.1f}")
            M(f"DevRebPh{'ABCD'[ph]}Local", 100 * np.mean([r["binding"] == "local" for r in seg]), "{:.0f}")
            if ph:
                prev = next((r["binding"] for r in reversed(rb) if r["i"] < ph * L), None)
                sw = next((r["i"] - ph * L for r in seg if r["binding"] != prev), None)
                M(f"DevRebPh{'ABCD'[ph]}Switch", "--" if sw is None else str(sw))
                miss = next((r["i"] for r in seg if not r["met"]), None)
                swi = next((r["i"] for r in seg if r.get("switched") and miss is not None and r["i"] >= miss), None)
                M(f"DevRebPh{'ABCD'[ph]}React", "--" if swi is None else str(swi - miss))
        cmp_ = [r for r in rb if r.get("probe")]
        M("DevRebAgree", 100 * np.mean([r["agree"] for r in cmp_]) if cmp_ else float("nan"), "{:.1f}"); M("DevRebProbes", len(cmp_), "{:d}")

# ---------------------------------------------------------------- E7 WiFi covariate (exploratory)
# Rows of exp-place carry t_end_ms from E3 on; for E2 and the E5 re-run the windows are reconstructed by spacing the
# (scenario, policy) runs evenly between the first and last telemetry sample (PREREG D7): exploratory only.
def e7(place, wifi, tag):
    rows = load(place); w = loadsafe(wifi)
    if not rows or not w: return
    w = [x for x in w if x.get("signal_dbm") is not None]
    if "t_end_ms" in rows[0]: t = lambda r: r["t_end_ms"] / 1e3
    else:
        keys = sorted({(r["scenario"], r["policy"]) for r in rows}, key=lambda k: (k[0], ["ours", "least-loaded", "local", "greedy"].index(k[1]) if k[1] in ("ours", "least-loaded", "local", "greedy") else 9))
        t0, t1 = min(x["t"] for x in w), max(x["t"] for x in w); step = (t1 - t0) / len(keys)
        pos = {k: t0 + (i + 1) * step for i, k in enumerate(keys)}; t = lambda r: pos[(r["scenario"], r["policy"])]
    names = {"rpi4": "raspi", "vf2": "visionfive2"}; X = []; Y = []
    for r in rows:
        h = names.get(r["home"]);
        if not h: continue
        te = t(r); s = [x["signal_dbm"] for x in w if x["host"] == h and te - 15 <= x["t"] <= te]
        if s: X.append(float(np.mean(s))); Y.append(1.0 if r["p99_met"] else 0.0)
    if len(X) > 10 and np.std(X) > 0:
        rho, p = stats.spearmanr(X, Y); M(f"WifiRho{tag}", rho, "{:+.2f}"); M(f"WifiP{tag}", p, "{:.2f}"); M(f"WifiN{tag}", len(X), "{:d}")
if done("crowd4"): e7("place_crowd4.jsonl", "../wifi_v3_crowd4.jsonl", "Crowd")
if done("accel"): e7("place_accel.jsonl", "../wifi_v3_accel.jsonl", "Accel")

with open(os.path.join(GEN, "v3.tex"), "w") as f:
    f.write("% generated by r2/scripts/analyze_v3.py (pre-registered analysis, PREREG.md)\n")
    for k in sorted(macros): f.write("\\newcommand{\\%s}{%s}\n" % (k, macros[k]))
print(len(macros), "macros;", "campaigns analysed:", [t for t in ("crowd4", "accel", "netem", "e8", "e9") if done(t)], "reps slots:", slots)
