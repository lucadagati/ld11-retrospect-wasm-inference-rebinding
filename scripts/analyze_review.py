#!/usr/bin/env python3
"""Robustness checks on the existing campaign data -> paper/generated/review.tex (macros \\vRev...).

No new runs. (1) How many requests each per-function p99 is estimated from (completed requests per window).
(2) The pre-registered crowd test (H1) repeated without windows of fewer than MINREQ completed requests.
(3) The cost of a rebinding in the failover runs: requests lost in the seconds after each rebinding, and the time
from fault to first rebinding."""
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
DATA = os.path.join(R, "data"); V3 = os.path.join(DATA, "v3")
P = os.environ.get("PAPER_DIR") or next((d for d in (os.path.join(R, "paper"), os.path.join(R, "..", "paper")) if os.path.isdir(d)), os.path.join(R, "paper"))
GEN = os.path.join(P, "generated"); os.makedirs(GEN, exist_ok=True)
MINREQ = 100
macros = {}
def M(name, val, fmt="{:.1f}"): macros["vRev" + name] = fmt.format(val) if not isinstance(val, str) else val
def PV(name, p): M(name, "{<}0.001" if p < 0.001 else "{{=}}{:.3f}".format(p))
def load(p): return [json.loads(l) for l in open(p)] if os.path.exists(p) else []

# ---------------------------------------------------------------- (1) requests per p99 window
FAMS = [("MlpMixed", os.path.join(DATA, "place_mixed.jsonl")), ("MlpStress", os.path.join(DATA, "place_stress.jsonl")),
        ("CnnMixed", os.path.join(DATA, "place_cnn_mixed.jsonl")), ("CnnStress", os.path.join(DATA, "place_cnn_stress.jsonl")),
        ("Crowd", os.path.join(V3, "place_crowd4.jsonl")), ("Accel", os.path.join(V3, "place_accel.jsonl"))]
allok = []; planner_ok = []
for tag, f in FAMS:
    rows = load(f)
    if not rows: continue
    ok = np.array([r["ok"] for r in rows]); allok += list(ok); planner_ok += [r["ok"] for r in rows if r["policy"] == "ours"]
    M(f"Samp{tag}Med", float(np.median(ok)), "{:.0f}")
allok = np.array(allok); planner_ok = np.array(planner_ok)
M("SampMed", float(np.median(allok)), "{:.0f}"); M("SampPfive", float(np.percentile(allok, 5)), "{:.0f}")
M("SampSmall", 100 * float(np.mean(allok < MINREQ)), "{:.1f}"); M("SampPlannerSmall", 100 * float(np.mean(planner_ok < MINREQ)), "{:.1f}")
M("MinReq", MINREQ, "{:d}")

# ---------------------------------------------------------------- (2) H1 without small windows
rows = load(os.path.join(V3, "place_crowd4.jsonl"))
if rows:
    by = collections.defaultdict(lambda: collections.defaultdict(list))
    for r in rows: by[r["policy"]][r["scenario"]].append(r)
    for base, t in (("least-loaded", "LL"), ("local", "Local")):
        # keep the functions whose windows hold at least MINREQ requests under both policies, paired by (scenario, app)
        d = []
        for sc in sorted(set(by["ours"]) & set(by[base])):
            a = {x["app"]: x for x in by["ours"][sc]}; b = {x["app"]: x for x in by[base][sc]}
            keep = [k for k in a if k in b and a[k]["ok"] >= MINREQ and b[k]["ok"] >= MINREQ]
            if keep: d.append(np.mean([a[k]["p99_met"] for k in keep]) - np.mean([b[k]["p99_met"] for k in keep]))
        d = np.array(d); p = float(stats.wilcoxon(d, alternative="greater").pvalue) if np.any(d != 0) else 1.0
        M(f"CrowdBigD{t}", 100 * d.mean(), "{:+.1f}"); PV(f"CrowdBigP{t}", p); M("CrowdBigScen", len(d), "{:d}")
    kept = sum(1 for p_ in ("ours", "least-loaded") for sc in by[p_] for x in by[p_][sc] if x["ok"] >= MINREQ)
    tot = sum(1 for p_ in ("ours", "least-loaded") for sc in by[p_] for x in by[p_][sc])
    M("CrowdBigKept", 100 * kept / tot, "{:.0f}")

# ---------------------------------------------------------------- (3) cost of a rebinding (adaptive failover runs)
met_bef = [0, 0]; met_aft = [0, 0]; lost_after = 0; n_rebind = 0; react = []; issued_after = 0; n_during = 0; n_back = 0
for f in (os.path.join(DATA, "failover.jsonl"), os.path.join(V3, "failover_real.jsonl"), os.path.join(V3, "failover_emulated.jsonl")):
    for x in load(f):
        if x["policy"] != "adaptive": continue
        ser = {s["s"]: s for s in x["series"]}
        fault = next(e["t"] for e in x["events"] if e["ev"] == "fault_injected")
        heal = next((e["t"] for e in x["events"] if e["ev"] == "fault_healed"), 1e9)
        rb = [e["t"] for e in x["events"] if e["ev"].startswith("rebind")]; e_ev = {e["t"]: e["ev"] for e in x["events"] if e["ev"].startswith("rebind")}
        if rb: react.append(rb[0] - fault)
        for t in rb:
            # a rebinding during an outage cannot be charged for errors caused by the outage itself: count only
            # rebindings while the old binding still answered (impairment) or after the fault healed
            if x["kind"] == "partition" and fault <= t < heal: continue
            n_rebind += 1; n_during += int(fault <= t < heal); n_back += int(e_ev[t] == "rebind_back")
            for s in range(int(t) - 3, int(t)):
                if s in ser and "viol" in ser[s]: met_bef[0] += ser[s]["ok"] - ser[s]["viol"]; met_bef[1] += ser[s]["ok"] + ser[s]["err"]
            for s in range(int(t) + 1, int(t) + 4):
                if s in ser and "viol" in ser[s]: met_aft[0] += ser[s]["ok"] - ser[s]["viol"]; met_aft[1] += ser[s]["ok"] + ser[s]["err"]
            for s in range(int(t), int(t) + 3):
                if s in ser: lost_after += ser[s]["err"]; issued_after += ser[s]["ok"] + ser[s]["err"]
M("RebindMetBefore", 100 * met_bef[0] / max(1, met_bef[1]), "{:.0f}"); M("RebindMetAfter", 100 * met_aft[0] / max(1, met_aft[1]), "{:.0f}")
M("RebindDuring", n_during, "{:d}"); M("RebindAfter", n_rebind - n_during, "{:d}"); M("RebindBack", n_back, "{:d}")
M("RebindN", n_rebind, "{:d}"); M("RebindLost", lost_after, "{:d}"); M("RebindReqs", issued_after, "{:d}")
M("RebindReactMin", min(react), "{:.1f}"); M("RebindReactMax", max(react), "{:.1f}")

# ---------------------------------------------------------------- (4) offline: back-to-back vs open-loop idle tail in the predictions
def prof(f):
    out = {}
    for r in load(f): out[(r["node"], r["backend"], r["model"])] = r
    return out
B2B = prof(os.path.join(DATA, "profile.jsonl")); OPEN = prof(os.path.join(DATA, "profile_open.jsonl"))
main_rows = []
for tag, f in FAMS[:4]: main_rows += load(f)
acc = {"open": [], "b2b": []}; fe = {"open": [], "b2b": []}
for r in main_rows:
    # the same rows as the prediction table (analyze.py): these policies, a finite prediction, no failed requests
    if r["policy"] not in ("ours", "ours-local", "local", "greedy", "accel-fit", "random"): continue
    if r["binding"].startswith("remote") or not (r.get("pred_p99_ms") or 0) > 0 or r["errors"] or r["dropped"] or r["p99_ms"] is None or r["p99_ms"] != r["p99_ms"]: continue
    k = (r["home"], r["binding"], r["model"])
    if k not in B2B or k not in OPEN: continue
    po = r["pred_p99_ms"]; pb = po - OPEN[k]["p99_us"] / 1e3 + B2B[k]["p99_us"] / 1e3
    for name, pr in (("open", po), ("b2b", pb)):
        ok_pred = pr <= r["slo_ms"]; acc[name].append(ok_pred == r["p99_met"])
        if ok_pred: fe[name].append(not r["p99_met"])
M("PredN", len(acc["open"]), "{:d}")
for name, t in (("open", "Open"), ("b2b", "Btb")):
    M(f"Pred{t}Acc", 100 * np.mean(acc[name]), "{:.0f}"); M(f"Pred{t}FalseOk", 100 * np.mean(fe[name]), "{:.0f}")

# ---------------------------------------------------------------- (5) planner vs heuristic on the final-build repetitions (Table S5 bottom)
pv = {}; gaps = {}
for fam, t in (("mixed", "MlpMixed"), ("stress", "MlpStress"), ("cnn-mixed", "CnnMixed"), ("cnn-stress", "CnnStress")):
    # the unit is the scenario: the per-run differences of a scenario are averaged over the three runs (n = 10),
    # because the runs of one scenario are not independent
    per_sc = collections.defaultdict(list)
    for slot in ("night", "morning", "afternoon"):
        rows = load(os.path.join(V3, f"rep_{slot}_{fam}.jsonl"))
        by = collections.defaultdict(lambda: collections.defaultdict(list))
        for r in rows: by[r["policy"]][r["scenario"]].append(r["p99_met"])
        for sc in sorted(set(by["ours"]) & set(by["least-loaded"])): per_sc[sc].append(np.mean(by["ours"][sc]) - np.mean(by["least-loaded"][sc]))
    d = np.array([np.mean(v) for _, v in sorted(per_sc.items())])
    pv[t] = float(stats.wilcoxon(d).pvalue) if np.any(d != 0) else 1.0; gaps[t] = 100 * d.mean()
    M(f"RepD{t}", gaps[t], "{:+.1f}"); M(f"RepN{t}", len(d), "{:d}"); PV(f"RepRaw{t}", pv[t])
order = sorted(pv, key=lambda k: pv[k]); run = 0.0
for i, k in enumerate(order):
    run = max(run, min(1.0, (len(order) - i) * pv[k])); PV(f"RepH{k}", run)
M("RepDMin", min(gaps.values()), "{:+.1f}"); M("RepDMax", max(gaps.values()), "{:+.1f}")
M("RepRawMin", min(pv.values()), "{:.3f}"); M("RepHMin", min(1.0, len(order) * pv[order[0]]), "{:.3f}")

# ---------------------------------------------------------------- (6) objectives a local engine could meet alone
def best_local(home, model):
    c = [OPEN[k]["p99_us"] / 1e3 for k in OPEN if k[0] == home and k[2] == model]
    if not c: c = [B2B[k]["p99_us"] / 1e3 for k in B2B if k[0] == home and k[2] == model]
    return min(c) if c else None
for tag, f in FAMS[:4]:
    rows = load(f); feas = {}
    for r in rows:
        bl = best_local(r["home"], r["model"])
        if bl is not None: feas[(r["scenario"], r["app"])] = bl <= r["slo_ms"]
    if not feas: continue
    M(f"LocFeas{tag}", 100 * np.mean(list(feas.values())), "{:.0f}")
    for pol, t in (("ours", "Ours"), ("local", "Local")):
        sel = [r["p99_met"] for r in rows if r["policy"] == pol and feas.get((r["scenario"], r["app"]))]
        if sel: M(f"LocFeas{tag}{t}Pct", 100 * np.mean(sel), "{:.1f}")

# ---------------------------------------------------------------- (7) only windows with >= 500 requests
for tag, f in FAMS[:5]:
    rows = load(f); by = collections.defaultdict(dict)
    for r in rows: by[r["policy"]][(r["scenario"], r["app"])] = r
    base = "least-loaded" if tag == "Crowd" else "local"
    keys = [k for k in by["ours"] if k in by[base] and by["ours"][k]["ok"] >= 500 and by[base][k]["ok"] >= 500]
    if keys:
        M(f"Big{tag}Ours", 100 * np.mean([by["ours"][k]["p99_met"] for k in keys]), "{:.1f}")
        M(f"Big{tag}Base", 100 * np.mean([by[base][k]["p99_met"] for k in keys]), "{:.1f}"); M(f"Big{tag}N", len(keys), "{:d}")

# ---------------------------------------------------------------- (8) does a strong node ever offload under contention?
crowd = load(os.path.join(V3, "place_crowd4.jsonl"))
pi = [r for r in crowd if r["policy"] == "ours" and r["home"] == "rpi4"]
if pi:
    M("PiRemotePct", 100 * np.mean([r["binding"].startswith("remote") for r in pi]), "{:.1f}"); M("PiN", len(pi), "{:d}")

# ---------------------------------------------------------------- (8) how much of the open/b2b tail factor Poisson queueing explains
# p99 of the sojourn time of an M/D/1 queue at the profiling utilisation (12 %), in service times (Lindley recursion)
_rng = np.random.default_rng(0); _a = _rng.exponential(1 / 0.12, 400000); _w = 0.0; _soj = np.empty(len(_a))
for _i, _x in enumerate(_a): _w = max(0.0, _w + 1.0 - _x); _soj[_i] = _w + 1.0
M("MdOneFactor", float(np.percentile(_soj, 99)), "{:.1f}")

# ---------------------------------------------------------------- (9) round-7 additions
# share of the planner's gain over always-local that the heuristic captures (pre-registered crowd sample, repetitions)
def _share(rows):
    by = collections.defaultdict(lambda: collections.defaultdict(list))
    for r in rows: by[r["policy"]][r["scenario"]].append(r["p99_met"])
    return {p: {s: float(np.mean(v)) for s, v in d.items()} for p, d in by.items()}
_cr = _share(load(os.path.join(V3, "place_crowd4.jsonl")))
if _cr:
    _sc = sorted(set(_cr["ours"]) & set(_cr["least-loaded"]) & set(_cr["local"]))
    _m = {p: np.mean([_cr[p][s] for s in _sc]) for p in ("ours", "least-loaded", "local")}
    M("CaptCrowd", 100 * (_m["least-loaded"] - _m["local"]) / (_m["ours"] - _m["local"]), "{:.0f}")
_capt = []; _hi = []
for fam, t in (("mixed", "MlpMixed"), ("stress", "MlpStress"), ("cnn-mixed", "CnnMixed"), ("cnn-stress", "CnnStress")):
    acc = collections.defaultdict(lambda: collections.defaultdict(list))
    for slot in ("night", "morning", "afternoon"):
        fr = _share(load(os.path.join(V3, f"rep_{slot}_{fam}.jsonl")))
        for p in ("ours", "least-loaded", "local"):
            for s, v in fr.get(p, {}).items(): acc[p][s].append(v)
    sc = sorted(set(acc["ours"]) & set(acc["least-loaded"]) & set(acc["local"]))
    m = {p: np.mean([np.mean(acc[p][s]) for s in sc]) for p in ("ours", "least-loaded", "local")}
    c = 100 * (m["least-loaded"] - m["local"]) / (m["ours"] - m["local"]); _capt.append(c); M(f"Capt{t}", c, "{:.0f}")
    d = 100 * np.array([np.mean(acc["ours"][s]) - np.mean(acc["least-loaded"][s]) for s in sorted(set(acc["ours"]) & set(acc["least-loaded"]))])
    rng = np.random.default_rng(0); bs = [rng.choice(d, len(d)).mean() for _ in range(2000)]; _hi.append(np.percentile(bs, 97.5))
M("CaptMin", min(_capt), "{:.0f}"); M("CaptMax", max(_capt), "{:.0f}")
M("RepHiMin", min(_hi), "{:.0f}"); M("RepHiMax", max(_hi), "{:.0f}")
# Spearman of predicted vs measured p99 without the overload values: predictions above the largest objective (200 ms)
_pr = [r for r in main_rows if r["policy"] in ("ours", "ours-local", "local", "greedy", "accel-fit", "random") and (r.get("pred_p99_ms") or 0) > 0
       and r["p99_ms"] is not None and r["p99_ms"] == r["p99_ms"] and not r["dropped"] and not r["errors"]]
_q = [r for r in _pr if r["pred_p99_ms"] <= 200.0]
M("RhoAll", stats.spearmanr([r["pred_p99_ms"] for r in _pr], [r["p99_ms"] for r in _pr]).correlation, "{:.2f}")
M("RhoCapped", stats.spearmanr([r["pred_p99_ms"] for r in _q], [r["p99_ms"] for r in _q]).correlation, "{:.2f}"); M("RhoCappedN", len(_q), "{:d}")
# near-deterministic service: back-to-back p99/p50 of the call latency for models of width >= 1024
_b = [r["p99_us"] / r["p50_us"] for r in load(os.path.join(DATA, "profile.jsonl")) if r["model"] in ("mlp1024", "mlp2048", "mlp4096") and r["p50_us"] > 0]
M("BtbRatioMin", min(_b), "{:.2f}"); M("BtbRatioMax", max(_b), "{:.2f}")

# ---------------------------------------------------------------- (10) round-8 additions
# open-loop / back-to-back p99 factor in every profiling round (October; December v3, used by the pre-registered runs; v4)
_rounds = [("October", ["profile.jsonl"], ["profile_open.jsonl"]),
           ("December (v3)", ["v3/profile.jsonl", "v3/profile_vf2.jsonl"], ["v3/profile_open.jsonl", "v3/profile_open_vf2.jsonl"]),
           ("December (v4)", ["v4/profile.jsonl"], ["v4/profile_open.jsonl"])]
_eng = [(("rpi4", "litert"), "Pi LiteRT"), (("rpi4", "r2q"), "Pi kernel"), (("vf2", "r2q"), "VF2 kernel"), (("coral", "tpu"), "Coral TPU"), (("coral", "r2q"), "Coral kernel"), (("vf2", "fpga"), "VF2 FPGA")]
_lit = []; _w64 = []; _util = []; _rows = []
for rname, bf, of in _rounds:
    B = {}; O = {}
    for f in bf:
        for x in load(os.path.join(DATA, f)): B[(x["node"], x["backend"], x["model"])] = x
    for f in of:
        for x in load(os.path.join(DATA, f)): O[(x["node"], x["backend"], x["model"])] = x
    cells = []
    for (n, e), lab in _eng:
        k = (n, e, "mlp64")
        if k in O and k in B and O[k]["n"] > 0 and B[k]["p99_us"] > 0:
            v = O[k]["p99_us"] / B[k]["p99_us"]; cells.append("%.1f" % v); _w64.append(v)
        else: cells.append("--")
    lr = [O[k]["p99_us"] / B[k]["p99_us"] for k in O if k[0] == "rpi4" and k[1] == "litert" and k[2].startswith("mlp") and k in B and O[k]["n"] > 0]
    cells.append(("%.1f--%.1f" % (min(lr), max(lr))) if lr else "--")
    _rows.append(rname + " & " + " & ".join(cells) + "\\\\")
    for k in O:
        if k[0] == "rpi4" and k[1] == "litert" and k[2].startswith("mlp") and k in B and O[k]["n"] > 0: _lit.append(O[k]["p99_us"] / B[k]["p99_us"])
        if k in B and O[k]["n"] > 0: _util.append((100 * O[k]["rate_hz"] * B[k]["p50_us"] / 1e6, k, O[k]["n"]))
M("DutyLitMin", min(_lit), "{:.1f}"); M("DutyLitMax", max(_lit), "{:.1f}")
M("DutyWsfMin", min(_w64), "{:.1f}"); M("DutyWsfMax", max(_w64), "{:.0f}")
_um = [u for u, k, n in _util if k[2].startswith("mlp")]; _uc = [u for u, k, n in _util if k[2].startswith("cnn")]
M("DutyUtilMlpMax", max(_um), "{:.0f}"); M("DutyUtilCnnMax", max(_uc) if _uc else 0, "{:.0f}")
M("DutySmallN", sum(1 for u, k, n in _util if n < 100), "{:d}"); M("DutyNMin", min(n for u, k, n in _util), "{:d}")
with open(os.path.join(GEN, "tab_duty_rounds.tex"), "w") as fo:
    fo.write("\\begin{tabular}{@{}l" + "r" * (len(_eng) + 1) + "@{}}\\toprule\nRound & " + " & ".join(l for _, l in _eng) + " & LiteRT, all widths\\\\\\midrule\n" + "\n".join(_rows) + "\n\\bottomrule\\end{tabular}\n")
# heuristic's share of the planner's gain over always-local, scenario-weighted, with a percentile bootstrap over scenarios
def _capt_ci(acc, sc):
    o = np.array([np.mean(acc["ours"][s]) for s in sc]); h = np.array([np.mean(acc["least-loaded"][s]) for s in sc]); l = np.array([np.mean(acc["local"][s]) for s in sc])
    rng = np.random.default_rng(0); bs = []
    for _ in range(2000):
        i = rng.integers(0, len(sc), len(sc)); den = (o[i] - l[i]).mean()
        if den != 0: bs.append(100 * (h[i] - l[i]).mean() / den)
    return np.percentile(bs, 2.5), np.percentile(bs, 97.5)
for fam, t in (("mixed", "MlpMixed"), ("stress", "MlpStress"), ("cnn-mixed", "CnnMixed"), ("cnn-stress", "CnnStress")):
    acc = collections.defaultdict(lambda: collections.defaultdict(list))
    for slot in ("night", "morning", "afternoon"):
        fr = _share(load(os.path.join(V3, f"rep_{slot}_{fam}.jsonl")))
        for p in ("ours", "least-loaded", "local"):
            for s, v in fr.get(p, {}).items(): acc[p][s].append(v)
    sc = sorted(set(acc["ours"]) & set(acc["least-loaded"]) & set(acc["local"]))
    lo, hi = _capt_ci(acc, sc); M(f"Capt{t}Lo", lo, "{:.0f}"); M(f"Capt{t}Hi", hi, "{:.0f}")
if _cr:
    acc = {p: {s: [_cr[p][s]] for s in _sc} for p in ("ours", "least-loaded", "local")}
    lo, hi = _capt_ci(acc, _sc); M("CaptCrowdLo", lo, "{:.0f}"); M("CaptCrowdHi", hi, "{:.0f}")
    d = np.array([_cr["ours"][s] - _cr["least-loaded"][s] for s in _sc])
    M("CrowdExactP", float(stats.wilcoxon(d, alternative="greater").pvalue), "{:.4f}"); M("CrowdExtraFns", 6 * d.mean(), "{:.1f}")

# ---------------------------------------------------------------- (11) round-9: sensitivity of the predictions to the occupancy and to c_s^2
def _wait99(s, load_, k, cs2):
    u = min(load_ / k, 10.0)
    if u >= 0.97 or u <= 0.01: return None if u >= 0.97 else 0.0
    wq = s * u ** (np.sqrt(2 * (k + 1)) - 1) / (k * (1 - u)) * (1 + cs2) / 2
    return (wq / u) * np.log(u / 0.01)
_srv = lambda res: 4 if res.endswith(":r2q") else 1
_sens = {"base": [], "b2b": [], "cs1": []}; _chk = []
for tag, f in FAMS[:4]:
    rows = [r for r in load(f) if r["policy"] in ("ours", "ours-local", "local", "greedy", "accel-fit", "random")]
    grp = collections.defaultdict(list)
    for r in rows: grp[(r["scenario"], r["policy"])].append(r)
    for _, rs in grp.items():
        loads = {"open": collections.defaultdict(float), "b2b": collections.defaultdict(float)}
        for r in rs:
            n, e = r["resource"].split(":", 1); k = (n, e, r["model"])
            if k in OPEN and k in B2B:
                loads["open"][r["resource"]] += r["rate_hz"] * OPEN[k]["p50_us"] * 1e-6
                loads["b2b"][r["resource"]] += r["rate_hz"] * B2B[k]["p50_us"] * 1e-6
        for r in rs:
            n, e = r["resource"].split(":", 1); k = (n, e, r["model"])
            if k not in OPEN or k not in B2B: continue
            if not (r.get("pred_p99_ms") or 0) > 0 or r["errors"] or r["dropped"] or r["p99_ms"] is None or r["p99_ms"] != r["p99_ms"]: continue
            kk = _srv(r["resource"]); so = OPEN[k]["p50_us"]; sb = B2B[k]["p50_us"]
            w0 = _wait99(so, loads["open"][r["resource"]], kk, 0.1)
            if w0 is None: continue   # overload value of the planner: not a queueing prediction
            if not r["binding"].startswith("remote"): _chk.append(abs(r["pred_p99_ms"] - (OPEN[k]["p99_us"] + w0) / 1e3) < 0.01 * r["pred_p99_ms"] + 0.01)
            base = r["pred_p99_ms"] - w0 / 1e3
            for name, w in (("base", w0), ("b2b", _wait99(sb, loads["b2b"][r["resource"]], kk, 0.1)), ("cs1", _wait99(so, loads["open"][r["resource"]], kk, 1.0))):
                pr = base + (w / 1e3 if w is not None else 1e9)
                _sens[name].append((pr <= r["slo_ms"], r["p99_met"]))
M("SensMatch", 100 * np.mean(_chk), "{:.0f}"); M("SensN", len(_sens["base"]), "{:d}")
for name, t in (("base", "Base"), ("b2b", "Btb"), ("cs1", "Csone")):
    v = _sens[name]; fo_ = [not met for ok, met in v if ok]
    M(f"Sens{t}FalseOk", 100 * np.mean(fo_), "{:.0f}"); M(f"Sens{t}Acc", 100 * np.mean([ok == met for ok, met in v]), "{:.0f}")
    M(f"Sens{t}Feas", 100 * np.mean([ok for ok, met in v]), "{:.0f}")
# failover under degradation: share of requests meeting the objective inside and outside the fault window
for x_ in []: pass
_fo = load(os.path.join(DATA, "failover.jsonl"))
for pol, t in (("static-remote", "Remote"), ("adaptive", "Adaptive"), ("static-local", "Local")):
    ins = []; outs = []
    for x in _fo:
        if x["kind"] != "impair" or x["policy"] != pol: continue
        for s_ in x["series"]:
            if s_["ok"] + s_["err"] == 0: continue
            met = (s_["ok"] - s_["viol"]) if "viol" in s_ else None
            if met is None: continue
            f0 = next(e["t"] for e in x["events"] if e["ev"] == "fault_injected"); f1 = next(e["t"] for e in x["events"] if e["ev"] == "fault_healed")
            (ins if f0 <= s_["s"] < f1 else outs).append((met, s_["ok"] + s_["err"]))
    if ins: M(f"FoIn{t}", 100 * sum(a for a, b in ins) / sum(b for a, b in ins), "{:.0f}")
    if outs: M(f"FoOut{t}", 100 * sum(a for a, b in outs) / sum(b for a, b in outs), "{:.0f}")
# lag of the applied fault behind its schedule (the loop applies it between controller steps), and attainment over the
# interval in which every policy had a healthy link (before the first injection and after the last logged heal)
_lag = [next(e["t"] for e in x["events"] if e["ev"] == "fault_healed") - x["heal_at"] for x in _fo if x["kind"] == "impair" and x["policy"] == "adaptive"]
M("FoHealLagMin", min(_lag), "{:.1f}"); M("FoHealLagMax", max(_lag), "{:.1f}")
_lagS = [next(e["t"] for e in x["events"] if e["ev"] == "fault_healed") - x["heal_at"] for x in _fo if x["policy"] != "adaptive"]
M("FoHealLagStaticMax", max(_lagS), "{:.1f}")
_hmax = max(next(e["t"] for e in x["events"] if e["ev"] == "fault_healed") for x in _fo if x["kind"] == "impair")
M("FoCommonFrom", np.ceil(_hmax), "{:.0f}")
for pol, t in (("static-remote", "Remote"), ("adaptive", "Adaptive"), ("static-local", "Local")):
    a = [0, 0]
    for x in _fo:
        if x["kind"] != "impair" or x["policy"] != pol: continue
        for s_ in x["series"]:
            if "viol" not in s_ or s_["ok"] + s_["err"] == 0: continue
            if s_["s"] < x["fail_at"] or s_["s"] >= np.ceil(_hmax): a[0] += s_["ok"] - s_["viol"]; a[1] += s_["ok"] + s_["err"]
    if a[1]: M(f"FoCommon{t}", 100 * a[0] / a[1], "{:.0f}")
# netem session: reaction of the adaptive rule to real impairment (first rebinding after the logged injection)
for fn, t in (("failover_real.jsonl", "Real"), ("failover_emulated.jsonl", "Emul")):
    xs = [x for x in load(os.path.join(V3, fn)) if x["policy"] == "adaptive"]
    for x in xs:
        f0 = next(e["t"] for e in x["events"] if e["ev"] == "fault_injected"); rb = [e["t"] for e in x["events"] if e["ev"].startswith("rebind") and e["t"] > f0]
        if rb: M(f"FoReact{t}", rb[0] - f0, "{:.1f}")
# exact report of the confirmatory test: normal approximation with ties dropped (Wilcoxon), and the effective n
if _cr:
    d = np.array([_cr["ours"][s] - _cr["least-loaded"][s] for s in _sc])
    M("CrowdApproxP", float(stats.wilcoxon(d, alternative="greater", method="approx").pvalue), "{:.4f}"); M("CrowdNonzero", int((d != 0).sum()), "{:d}")

# ---------------------------------------------------------------- (12) fidelity of LiteRT and the TPU for the CNNs (same deterministic inputs on both)
_cf = [r for r in load(os.path.join(DATA, "profile.jsonl")) if r["backend"] in ("litert", "tpu") and r["model"].startswith("cnn") and "mismatch_frac" in r]
if _cf:
    M("FidCnnMin", 100 * min(r["mismatch_frac"] for r in _cf), "{:.0f}"); M("FidCnnMax", 100 * max(r["mismatch_frac"] for r in _cf), "{:.0f}")
    M("FidCnnMaxDiff", max(r["max_diff"] for r in _cf), "{:d}")

# ---------------------------------------------------------------- (13) round-11: queueing-only expectation of every open-loop profile
# Poisson arrivals at the profiling rate (runner.rs draws exponential gaps), service times lognormal with the
# back-to-back p50 and p99 of the same engine and model, c servers: 2 for the in-process kernel (the runner keeps two
# calls in flight), 1 for a worker (LiteRT, TPU, FPGA serve one call at a time).  The excess factor is the measured
# open-loop p99 over this queueing-only p99: what queueing at the profiling load does not explain.
def _q99(rate, p50, p99, c, n=40000, seed=1):
    g = np.random.default_rng(seed); sig = max(np.log(max(p99, p50 * 1.0001) / p50), 1e-6) / 2.326
    sv = p50 * np.exp(sig * g.standard_normal(n)); ar = np.cumsum(g.exponential(1e6 / rate, n)); free = [0.0] * c; soj = np.empty(n)
    for i in range(n):
        j = 0 if c == 1 or free[0] <= free[1] else 1
        st = max(ar[i], free[j]); free[j] = st + sv[i]; soj[i] = free[j] - ar[i]
    return float(np.percentile(soj[n // 10:], 99))
_exlitround = []; _qf = []; _ex = []; _exlit = []; _exw64 = []; _ou = []; _shr = []; _qrows = []
for rname, bf, of in _rounds:
    B = {}; O = {}
    for f in bf:
        for x in load(os.path.join(DATA, f)): B[(x["node"], x["backend"], x["model"])] = x
    for f in of:
        for x in load(os.path.join(DATA, f)): O[(x["node"], x["backend"], x["model"])] = x
    cells = []
    for (n_, e_), lab in _eng:
        k = (n_, e_, "mlp64")
        cells.append("--")
        if k in O and k in B and O[k]["n"] > 0 and B[k]["p99_us"] > 0:
            c = 2 if e_ == "r2q" else 1; q = _q99(O[k]["rate_hz"], B[k]["p50_us"], B[k]["p99_us"], c)
            cells[-1] = "%.1f" % (O[k]["p99_us"] / q)
    for k in O:
        if k not in B or O[k]["n"] <= 0 or B[k]["p99_us"] <= 0: continue
        c = 2 if k[1] == "r2q" else 1; q = _q99(O[k]["rate_hz"], B[k]["p50_us"], B[k]["p99_us"], c)
        qf = q / B[k]["p99_us"]; ex = O[k]["p99_us"] / q; _qf.append((qf, k)); _ex.append(ex)
        _ou.append((100 * O[k]["rate_hz"] * O[k]["p50_us"] / 1e6 / c, k))
        if O[k]["p99_us"] > B[k]["p99_us"]: _shr.append((q - B[k]["p99_us"]) / (O[k]["p99_us"] - B[k]["p99_us"]))
        if k[0] == "rpi4" and k[1] == "litert" and k[2].startswith("mlp"): _exlit.append(ex)
        if k[2] == "mlp64": _exw64.append((ex, k))
    lr = [O[k]["p99_us"] / _q99(O[k]["rate_hz"], B[k]["p50_us"], B[k]["p99_us"], 1) for k in O if k[0] == "rpi4" and k[1] == "litert" and k[2].startswith("mlp") and k in B and O[k]["n"] > 0]
    cells.append(("%.1f--%.1f" % (min(lr), max(lr))) if lr else "--")
    if lr: _exlitround.append(max(lr))
    _qrows.append(rname + " & " + " & ".join(cells) + "\\\\")
with open(os.path.join(GEN, "tab_duty_excess.tex"), "w") as fo:
    fo.write("\\begin{tabular}{@{}l" + "r" * (len(_eng) + 1) + "@{}}\\toprule\nRound & " + " & ".join(l for _, l in _eng) + " & LiteRT, all widths\\\\\\midrule\n" + "\n".join(_qrows) + "\n\\bottomrule\\end{tabular}\n")
_qm = [q for q, k in _qf if k[2].startswith("mlp")]
M("QueueFacMin", min(_qm), "{:.2f}"); M("QueueFacMax", max(_qm), "{:.1f}")
M("QueueFacWsixfourMax", max(q for q, k in _qf if k[2] == "mlp64"), "{:.2f}")
M("QueueFacTpuMax", max(q for q, k in _qf if k[1] == "tpu" and k[2].startswith("mlp")), "{:.1f}")
M("ExcessLitRoundMin", min(_exlitround), "{:.1f}"); M("ExcessLitMin", min(_exlit), "{:.1f}"); M("ExcessLitMax", max(_exlit), "{:.1f}")
M("ExcessWsixfourMin", min(e for e, k in _exw64), "{:.1f}"); M("ExcessWsixfourMax", max(e for e, k in _exw64), "{:.0f}")
M("ExcessTpuWsixfour", max(e for e, k in _exw64 if k[1] == "tpu"), "{:.1f}")
M("ExcessBelowOne", sum(1 for e in _ex if e < 1.0), "{:d}"); M("ExcessN", len(_ex), "{:d}")
M("OpenUtilMlpMax", max(u for u, k in _ou if k[2].startswith("mlp")), "{:.0f}")
M("OpenUtilWsixfourMax", max(u for u, k in _ou if k[2] == "mlp64"), "{:.0f}")
M("QueueShareMed", 100 * float(np.median(_shr)), "{:.0f}")
# service variability of the local engines alone (lognormal fit to back-to-back p50/p99, all rounds)
_cs = []
for rname, bf, of in _rounds:
    for f in bf:
        for x in load(os.path.join(DATA, f)):
            if x["backend"].startswith("remote") or x["p50_us"] <= 0: continue
            _cs.append(np.exp((np.log(max(x["p99_us"], x["p50_us"]) / x["p50_us"]) / 2.326) ** 2) - 1)
M("CsLocMed", float(np.median(_cs)), "{:.3f}"); M("CsLocPninety", float(np.percentile(_cs, 90)), "{:.2f}")
M("CsLocAbove", 100 * np.mean([c > 0.1 for c in _cs]), "{:.0f}"); M("CsLocN", len(_cs), "{:d}")

# ---------------------------------------------------------------- (14) round-13: incidents of the pre-registered campaigns
# crowd sample without the scenarios around the logged Wi-Fi outage of the VisionFive (PREREG D7, scenario ~40;
# the aborted deployment of scenario 42 was re-run once, as registered)
if _cr:
    _sx = [s for s in _sc if not (35 <= int(s) <= 45)]
    d = np.array([_cr["ours"][s] - _cr["least-loaded"][s] for s in _sx])
    M("CrowdExclD", 100 * d.mean(), "{:+.1f}"); M("CrowdExclP", float(stats.wilcoxon(d, alternative="greater").pvalue), "{:.3f}"); M("CrowdExclN", len(_sx), "{:d}")
# repetitions: one planner run (CNN stress, morning, scenario 2) failed its deployment health check twice and was
# dropped as registered; the same family with that scenario removed from every run and policy
acc = collections.defaultdict(lambda: collections.defaultdict(list)); runs = {}
for slot in ("night", "morning", "afternoon"):
    fr = _share(load(os.path.join(V3, f"rep_{slot}_cnn-stress.jsonl")))
    runs[slot] = fr
    for p_ in ("ours", "least-loaded"):
        for s_, v in fr.get(p_, {}).items(): acc[p_][s_].append(v)
_full = sorted(s_ for s_ in acc["ours"] if len(acc["ours"][s_]) == 3 and len(acc["least-loaded"][s_]) == 3)
d = np.array([np.mean(acc["ours"][s_]) - np.mean(acc["least-loaded"][s_]) for s_ in _full])
M("RepCnnStressExclD", 100 * d.mean(), "{:+.1f}"); M("RepCnnStressExclN", len(_full), "{:d}")
M("RepCnnStressExclP", float(stats.wilcoxon(d).pvalue) if np.any(d != 0) else 1.0, "{:.3f}")
M("RepCnnStressExclOurs", 100 * np.mean([np.mean([runs[sl]["ours"][s_] for s_ in _full]) for sl in runs]), "{:.1f}")

with open(os.path.join(GEN, "review.tex"), "w") as fo:
    fo.write("% generated by r2/scripts/analyze_review.py -- do not edit\n")
    for k in sorted(macros): fo.write("\\newcommand{\\%s}{%s}\n" % (k, macros[k]))
print("\n".join(f"{k} = {v}" for k, v in sorted(macros.items())))
