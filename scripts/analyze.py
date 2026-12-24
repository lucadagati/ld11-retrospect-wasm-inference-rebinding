#!/usr/bin/env python3
"""Turn data/*.jsonl into paper macros, tables and figures (paper/generated, paper/figs). Numbers in the paper come only from here."""
import json, os, sys, collections, math
import numpy as np
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

R = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
D = os.path.join(R, "data")
P = os.environ.get("PAPER_DIR") or next((d for d in (os.path.join(R, "paper"), os.path.join(R, "..", "paper")) if os.path.isdir(d)), os.path.join(R, "paper"))  # paper sources: <repo>/paper, or ../paper in the working copy
GEN = os.path.join(P, "generated"); FIG = os.path.join(P, "figs")
os.makedirs(GEN, exist_ok=True); os.makedirs(FIG, exist_ok=True)
macros = {}
def M(name, val, fmt="{:.1f}"):
    macros[name] = fmt.format(val) if not isinstance(val, str) else val
def load(f):
    p = os.path.join(D, f)
    return [json.loads(l) for l in open(p)] if os.path.exists(p) else []

# Okabe-Ito colour-blind safe categorical order, thin marks, direct labels, one axis per chart
C = ["#0072B2", "#D55E00", "#009E73", "#CC79A7", "#E69F00", "#56B4E9", "#555555", "#F0E442"]
plt.rcParams.update({"font.size": 8, "axes.spines.top": False, "axes.spines.right": False, "axes.linewidth": 0.6,
                     "lines.linewidth": 1.2, "lines.markersize": 3.5, "axes.grid": True, "grid.alpha": 0.25, "grid.linewidth": 0.4,
                     "legend.frameon": False, "figure.dpi": 150, "savefig.bbox": "tight", "pdf.fonttype": 42})
def w(m): return int(m.replace("mlp", ""))

# ------------------------------------------------------------------ E0: engine profile
prof = [r for r in load("profile.jsonl") if r["model"].startswith("mlp")]
T = collections.defaultdict(dict)
for r in prof: T[(r["node"], r["backend"])][w(r["model"])] = r
def svc(n, b, m): return T[(n, b)][m]["svc_p50_us"]
def call(n, b, m, q="p50_us"): return T[(n, b)][m][q]
if prof:
    fig, ax = plt.subplots(figsize=(3.4, 2.5))
    sty = [("rpi4", "r2q", "RPi4 native kernel", C[0], "-"), ("rpi4", "litert", "RPi4 LiteRT", C[0], "--"), ("vf2", "r2q", "VF2 (RISC-V) native kernel", C[1], "-"),
           ("coral", "r2q", "Coral A35 native kernel", C[2], "-"), ("coral", "tpu", "Coral Edge TPU", C[3], "-")]
    for n, b, lab, col, ls in sty:
        if (n, b) in T:
            ws = sorted(T[(n, b)]); ax.plot(ws, [svc(n, b, m) / 1e3 for m in ws], ls, color=col, marker="o", label=lab)
    ax.set_xscale("log", base=2); ax.set_yscale("log"); ax.set_xlabel("hidden width of the INT8 MLP"); ax.set_ylabel("engine service time (ms)")
    ax.set_xticks([64, 256, 1024, 4096]); ax.set_xticklabels(["64", "256", "1024", "4096"])
    ax.legend(fontsize=6, loc="upper left"); fig.savefig(os.path.join(FIG, "fig_engines.pdf")); plt.close(fig)
    M("tpuCliffX", svc("coral", "tpu", 4096) / svc("coral", "tpu", 2048), "{:.0f}")
    M("tpuTwoK", svc("coral", "tpu", 2048) / 1e3, "{:.2f}"); M("tpuFourK", svc("coral", "tpu", 4096) / 1e3, "{:.0f}")
    M("rpiLitertTwoK", svc("rpi4", "litert", 2048) / 1e3, "{:.2f}")
    M("vfTwoK", svc("vf2", "r2q", 2048) / 1e3, "{:.1f}"); M("vfFourK", svc("vf2", "r2q", 4096) / 1e3, "{:.0f}")
    M("rpiNativeFourK", svc("rpi4", "r2q", 4096) / 1e3, "{:.1f}"); M("rpiLitertFourK", svc("rpi4", "litert", 4096) / 1e3, "{:.1f}")
    M("litertOverNativeX", svc("rpi4", "r2q", 4096) / svc("rpi4", "litert", 4096), "{:.1f}")
    M("vfOverRpiX", svc("vf2", "r2q", 2048) / svc("rpi4", "r2q", 2048), "{:.1f}")
    M("tpuOverCoralCpuX", svc("coral", "r2q", 2048) / svc("coral", "tpu", 2048), "{:.1f}")
    # engine fidelity vs the reference integer kernel
    mm = [(r["node"], r["backend"], r["mismatch_frac"], r["max_diff"]) for r in prof if r["backend"] in ("tpu", "litert")]
    for b in ("tpu", "litert"):
        xs = [x for x in mm if x[1] == b]
        if xs:
            M(f"{b}MismatchPct", 100 * float(np.mean([x[2] for x in xs])), "{:.0f}"); M(f"{b}MaxDiff", max(x[3] for x in xs), "{:.0f}")
    for b in ("tpu", "litert"):
        for wd in (256, 2048):
            xs = [r["mismatch_frac"] for r in prof if r["backend"] == b and w(r["model"]) == wd]
            if xs: M(f"{b}Mismatch{ {256:'Small',2048:'Large'}[wd] }Pct", 100 * float(np.mean(xs)), "{:.0f}")
    M("ioOverheadCoralUs", np.median([T[("coral", "tpu")][m]["p50_us"] - T[("coral", "tpu")][m]["svc_p50_us"] for m in (64, 128, 256, 512)]), "{:.0f}")

# ------------------------------------------------------------------ E1: wasm boundary
wo = load("wasm_overhead.jsonl")
if wo:
    t = collections.defaultdict(dict)
    for r in wo:
        res = r.get("result")
        if isinstance(res, dict): t[(r["board"], r["guest"])][int(res["model"].replace("mlp", ""))] = res
    fig, ax = plt.subplots(figsize=(3.4, 2.4))
    for i, bd in enumerate(["rpi4", "vf2"]):
        if (bd, "g-nn") in t:
            ws = sorted(t[(bd, "g-nn")])
            ratio = [t[(bd, "g-native")][m]["wall_us_p50"] / t[(bd, "g-nn")][m]["wall_us_p50"] for m in ws if m in t[(bd, "g-native")]]
            if not ratio: continue   # the in-sandbox guest does not compile on the VisionFive (no data, no legend entry)
            ax.plot(ws[:len(ratio)], ratio, marker="o", color=C[i], label={"rpi4": "RPi4 (aarch64)", "vf2": "VF2 (riscv64)"}[bd])
    ax.axhline(1, color="#555", lw=0.6); ax.set_xscale("log", base=2); ax.set_xlabel("hidden width"); ax.set_ylabel("in-sandbox / host-offload latency")
    ax.set_xticks([64, 256, 1024, 4096]); ax.set_xticklabels(["64", "256", "1024", "4096"]); ax.legend(fontsize=6)
    fig.savefig(os.path.join(FIG, "fig_boundary.pdf")); plt.close(fig)
    for bd in ("rpi4", "vf2"):
        if (bd, "g-nn") in t and 2048 in t[(bd, "g-nn")] and 2048 in t[(bd, "g-native")]:
            M(f"{bd}InguestX", t[(bd, "g-native")][2048]["wall_us_p50"] / t[(bd, "g-nn")][2048]["wall_us_p50"], "{:.1f}")
        if (bd, "g-nn") in t and 64 in t[(bd, "g-nn")]:
            r = t[(bd, "g-nn")][64]; M(f"{bd}BoundaryUs", r["wall_us_p50"] - r["svc_us_p50"], "{:.1f}")

# ------------------------------------------------------------------ security / crash
at = load("attacks.jsonl")
if at:
    M("attackTotal", len(at), "{:d}"); M("attackPass", sum(1 for r in at if r["pass"]), "{:d}")
    rows = collections.OrderedDict()
    for r in at: rows.setdefault(r["attack"], {})[r["dev"]] = r["pass"]
    devs = ["rpi4", "vf2", "coral"]
    with open(os.path.join(GEN, "tab_attacks.tex"), "w") as f:
        f.write("\\begin{tabular}{@{}lccc@{}}\\toprule\nAttack & RPi4 & VF2 & Coral\\\\\\midrule\n")
        for a, v in rows.items():
            a2 = a.replace("_", "\\_").replace("&", "\\&")
            f.write(a2 + " & " + " & ".join(("rejected" if v.get(d) else ("n/a" if d not in v else "\\textbf{missed}")) for d in devs) + "\\\\\n")
        f.write("\\bottomrule\\end{tabular}\n")
cr = load("crash.jsonl")
if cr:
    M("crashTrials", len(cr), "{:d}"); M("crashConsistent", sum(1 for r in cr if r["consistent"] and r["app_runs"]), "{:d}")
    for d in ("rpi4", "vf2", "coral"):
        M(f"crash{d.capitalize()}", sum(1 for r in cr if r["dev"] == d), "{:d}")

# ------------------------------------------------------------------ E2: crossover
cx = [r for r in load("crossover.jsonl") if r["model"].startswith("mlp")]
if cx and prof:
    loc = {}
    for r in prof:
        if not r["backend"].startswith("remote"): loc[(r["node"], r["backend"], w(r["model"]))] = r
    def local_best(home, m): return min(loc[(home, b, m)]["p50_us"] for b in ("r2q", "litert", "tpu") if (home, b, m) in loc)
    fig, axs = plt.subplots(1, 2, figsize=(7.0, 2.0), sharex=True)
    for ax, m in zip(axs, (2048, 4096)):
        for (home, spec, col, ls, lab) in [("vf2", "remote:rpi4:r2q", C[0], "-", "VF2 $\\to$ RPi4 kernel"), ("vf2", "remote:coral:tpu", C[3], "-", "VF2 $\\to$ Coral TPU"), ("rpi4", "remote:vf2:r2q", C[1], "--", "RPi4 $\\to$ VF2 kernel")]:
            rs = sorted([r for r in cx if r["home"] == home and r["binding"] == spec and w(r["model"]) == m], key=lambda r: r["delay_ms"])
            if rs: ax.plot([r["delay_ms"] for r in rs], [r["p50_us"] / 1e3 for r in rs], ls, marker="o", color=col, label=lab)
        # the best local engine of each caller (dotted, in the colour of the caller's curves' home)
        ax.axhline(local_best("vf2", m) / 1e3, color=C[2], lw=0.9, ls=":", label="VF2 local (best)")
        ax.axhline(local_best("rpi4", m) / 1e3, color=C[4], lw=0.9, ls=":", label="RPi4 local (best)")
        ax.set_xlabel("injected one-way delay on the remote call (ms)"); ax.set_title("width %d" % m, fontsize=8); ax.set_yscale("log")
        ax.yaxis.set_major_formatter(matplotlib.ticker.FormatStrFormatter("%g")); ax.yaxis.set_minor_formatter(matplotlib.ticker.NullFormatter())
        ax.set_ylabel("call latency p50 (ms)")
    h_, l_ = axs[0].get_legend_handles_labels(); fig.legend(h_, l_, loc="upper center", ncol=5, fontsize=6, frameon=False)
    fig.tight_layout(rect=[0, 0, 1, 0.88]); fig.savefig(os.path.join(FIG, "fig_crossover.pdf")); plt.close(fig)
    for m in (2048, 4096):
        for home, spec, tag in [("vf2", "remote:rpi4:r2q", "VfRpi"), ("vf2", "remote:coral:tpu", "VfTpu")]:
            rs = sorted([r for r in cx if r["home"] == home and r["binding"] == spec and w(r["model"]) == m], key=lambda r: r["delay_ms"])
            better = [r["delay_ms"] for r in rs if r["p50_us"] < local_best(home, m)]
            M(f"cross{tag}{ {2048:'TwoK',4096:'FourK'}[m] }", max(better) if better else 0, "{:.0f}")
    M("rpiRemoteBestDelta", min(r["p50_us"] / local_best("rpi4", w(r["model"])) for r in cx if r["home"] == "rpi4" and r["delay_ms"] == 0), "{:.1f}")

# ------------------------------------------------------------------ E3: failover
fo = load("failover.jsonl")
if fo:
    fig, axs = plt.subplots(2, 1, figsize=(3.4, 4.0), sharex=False, sharey=True)
    lab = {"static-remote": ("static remote", C[1]), "static-local": ("static local", C[6]), "adaptive": ("adaptive (controller)", C[0])}
    for ax, kind in zip(axs, ("impair", "partition")):
        for pol in ("static-local", "static-remote", "adaptive"):
            rs = [r for r in fo if r["policy"] == pol and r["kind"] == kind]
            if not rs: continue
            r = rs[-1]
            # seconds without any completed request are gaps, not interpolated; seconds with failed requests are marked
            xs = [s["s"] for s in r["series"]]; ys = [s["p99"] if s["ok"] > 0 and s["p99"] is not None and s["p99"] == s["p99"] else float("nan") for s in r["series"]]
            ax.plot(xs, ys, color=lab[pol][1], label=lab[pol][0], lw=1.0 if pol != "adaptive" else 1.5)
            fx = [s["s"] for s in r["series"] if s["err"] > 0]
            if fx: ax.plot(fx, [1500 if pol == "static-remote" else 1100] * len(fx), ls="none", marker="x", ms=2.5, color=lab[pol][1])
        r0 = [r for r in fo if r["kind"] == kind][-1]
        ax.axhline(r0["slo_ms"], color="#555", lw=0.6, ls="--"); ax.axvspan(r0["fail_at"], r0["heal_at"], color="#999", alpha=0.12)
        ax.set_yscale("log"); ax.yaxis.set_major_locator(matplotlib.ticker.LogLocator(base=10, subs=(1, 3))); ax.yaxis.set_major_formatter(matplotlib.ticker.FormatStrFormatter("%g")); ax.set_xlabel("time (s)"); ax.set_title({"impair": "link degradation (+120 ms, stalls)", "partition": "peer outage (RPi4 agent stopped)"}[kind], fontsize=8)
    axs[0].set_ylabel("p99 per second (ms)"); axs[1].set_ylabel("p99 per second (ms)")
    h_, l_ = axs[0].get_legend_handles_labels(); fig.legend(h_, l_, loc="lower center", ncol=3, fontsize=6, frameon=False)
    fig.tight_layout(rect=[0, 0.06, 1, 1]); fig.savefig(os.path.join(FIG, "fig_failover.pdf")); plt.close(fig)
    for kind in ("impair", "partition"):
        for pol in ("static-remote", "static-local", "adaptive"):
            rs = [r for r in fo if r["policy"] == pol and r["kind"] == kind]
            if not rs: continue
            k = kind[:3] + {"static-remote": "SR", "static-local": "SL", "adaptive": "AD"}[pol]
            M("fo" + k + "Reps", len(rs), "{:d}")
            M("fo" + k + "Attain", 100 * float(np.mean([r["attain"] for r in rs])), "{:.0f}"); M("fo" + k + "Err", float(np.mean([r["errors"] for r in rs])), "{:.0f}")
            ps = []
            for r in rs:
                fw = [s_ for s_ in r["series"] if r["fail_at"] + 3 <= s_["s"] <= r["heal_at"] - 1 and s_["p99"] == s_["p99"] and s_["p99"] is not None]
                if fw: ps.append(float(np.median([s_["p99"] for s_ in fw])))
            if ps: M("fo" + k + "P", float(np.median(ps)), "{:.0f}")
            if pol == "adaptive":
                det = [[e for e in r["events"] if e["ev"] == "rebind"][0]["t"] - r["fail_at"] for r in rs if any(e["ev"] == "rebind" for e in r["events"])]
                if det: M("fo" + k + "Detect", float(np.median(det)), "{:.1f}"); M("fo" + k + "DetectMax", max(det), "{:.1f}")
                back = []
                for r in rs:
                    bb = [e for e in r["events"] if e["ev"] in ("rebind", "rebind_back") and e["t"] > r["heal_at"]]
                    if bb: back.append(bb[0]["t"] - r["heal_at"])
                if back: M("fo" + k + "Back", float(np.median(back)), "{:.1f}")
                tos = collections.Counter([e for e in r["events"] if e["ev"] == "rebind"][0].get("to", "?") for r in rs if any(e["ev"] == "rebind" for e in r["events"]))
                if tos: M("fo" + k + "To", tos.most_common(1)[0][0].replace("remote:", "").replace(":", "/"), "{}")

# ------------------------------------------------------------------ E4: placement campaigns (two families)
from scipy import stats
# Per-scenario differences are differences of fractions (k/n); floating-point noise would break ties that are exact,
# so scipy would rank them as distinct and skip its tie correction. Round before ranking.
_wilcoxon_raw = stats.wilcoxon
def _wilcoxon_ties(x, *a, **k):
    import numpy as _np
    return _wilcoxon_raw(_np.round(_np.asarray(x, dtype=float), 9), *a, **k)
stats.wilcoxon = _wilcoxon_ties
POLS = ["ours", "ours-local", "ours-noq", "ours-nonet", "local", "accel-fit", "greedy", "random"]
NAMES = {"ours": "\\textsc{Retrospect} planner", "ours-local": "planner, local engines only", "ours-noq": "planner w/o queueing", "ours-nonet": "planner w/o network",
         "local": "always local (best engine)", "accel-fit": "offload if model fits TPU", "greedy": "fastest engine (idle)", "random": "random binding"}
TAG = {"ours": "Ours", "ours-local": "OursLocal", "ours-noq": "OursNoQ", "ours-nonet": "OursNoNet", "local": "Local", "accel-fit": "AccelFit", "greedy": "Greedy", "random": "Random"}
FAM = [("Mixed", "place_mixed.jsonl"), ("Stress", "place_stress.jsonl"), ("CnnMixed", "place_cnn_mixed.jsonl"), ("CnnStress", "place_cnn_stress.jsonl")]
allstat = {}
allrows = []
for fam, fn in FAM:
    pl = load(fn)
    if not pl: continue
    allrows += pl
    by = collections.defaultdict(lambda: collections.defaultdict(list))
    for r in pl: by[r["policy"]][r["scenario"]].append(r)
    scen = sorted(set(r["scenario"] for r in pl))
    full = [sc for sc in scen if all(sc in by[p] for p in POLS if p in by)]
    M(f"pl{fam}Scen", len(full), "{:d}"); M(f"pl{fam}Apps", sum(len(by["ours"][sc]) for sc in full if "ours" in by), "{:d}")
    stat = {}
    for p in POLS:
        if p not in by: continue
        fr = [np.mean([a["p99_met"] for a in by[p][sc]]) for sc in full]
        allmet = [all(a["p99_met"] for a in by[p][sc]) for sc in full]
        err = [sum(a["errors"] + a["dropped"] for a in by[p][sc]) / max(1, sum(a["ok"] + a["errors"] + a["dropped"] for a in by[p][sc])) for sc in full]
        bs = [np.mean(np.random.default_rng(i).choice(fr, len(fr))) for i in range(2000)]
        stat[p] = dict(fr=fr, mean=100 * np.mean(fr), lo=100 * np.percentile(bs, 2.5), hi=100 * np.percentile(bs, 97.5), allmet=100 * np.mean(allmet), err=100 * np.mean(err))
        M(f"pl{fam}{TAG[p]}Pct", stat[p]["mean"], "{:.1f}"); M(f"pl{fam}{TAG[p]}All", stat[p]["allmet"], "{:.0f}"); M(f"pl{fam}{TAG[p]}Failed", stat[p]["err"], "{:.1f}")
    allstat[fam] = stat
    if "ours" in stat:
        for p in POLS:
            if p == "ours" or p not in stat: continue
            d = np.array(stat["ours"]["fr"]) - np.array(stat[p]["fr"])
            try: pv = stats.wilcoxon(d).pvalue if np.any(d != 0) else 1.0
            except ValueError: pv = 1.0
            M(f"pl{fam}P{TAG[p]}", pv, "{:.3f}"); M(f"pl{fam}D{TAG[p]}", 100 * np.mean(d), "{:+.1f}")
    # Holm correction over the comparisons of this family; sensitivity with a minimum sample size per function
    if "ours" in stat:
        pv = {p: float(stats.wilcoxon(np.array(stat["ours"]["fr"]) - np.array(stat[p]["fr"])).pvalue) if np.any(np.array(stat["ours"]["fr"]) != np.array(stat[p]["fr"])) else 1.0 for p in POLS if p != "ours" and p in stat}
        order = sorted(pv, key=lambda k: pv[k]); m_ = len(order); run = 0.0
        for i_, k in enumerate(order):
            run = max(run, min(1.0, (m_ - i_) * pv[k])); M(f"pl{fam}H{TAG[k]}", run, "{:.3f}")
        big = [sc for sc in full if all(len(by[p][sc]) and all(a["ok"] >= 100 for a in by[p][sc]) for p in ("ours", "local"))]
        M(f"pl{fam}MinScen", len(big), "{:d}")
        if len(big) > 5:
            for p in ("ours", "local", "ours-local"):
                M(f"pl{fam}Min{TAG[p]}Pct", 100 * np.mean([np.mean([a["p99_met"] for a in by[p][sc]]) for sc in big]), "{:.1f}")
        remfrac = np.mean([a["binding"].startswith("remote") for sc in full for a in by["ours"][sc]])
        M(f"pl{fam}RemFrac", 100 * remfrac, "{:.0f}")
    with open(os.path.join(GEN, f"tab_place_{fam.lower()}.tex"), "w") as f:
        f.write("\\begin{tabular}{@{}lrrrr@{}}\\toprule\nPolicy & Met (\\%) & 95\\% CI & All met (\\%) & Failed (\\%)\\\\\\midrule\n")
        for p in POLS:
            if p in stat:
                s_ = stat[p]; b = "\\textbf{" if p == "ours" else ""; e = "}" if p == "ours" else ""
                f.write(f"{b}{NAMES[p]}{e} & {s_['mean']:.1f} & [{s_['lo']:.1f}, {s_['hi']:.1f}] & {s_['allmet']:.0f} & {s_['err']:.1f}\\\\\n")
        f.write("\\bottomrule\\end{tabular}\n")
def place_fig(fams, fname):
    fams = [f for f in fams if f in allstat]
    if not fams: return
    fig, axs = plt.subplots(2, 2, figsize=(7.0, 4.3), sharey="row")
    for ax, fam in zip(axs.ravel(), fams):
        stat = allstat[fam]
        ps = [p for p in POLS if p in stat]
        for i, p in enumerate(ps):
            ax.barh(i, stat[p]["mean"], color=C[0] if p == "ours" else ("#999" if p.startswith("ours-") else C[6]), height=0.6)
            ax.plot([stat[p]["lo"], stat[p]["hi"]], [i, i], color="k", lw=0.8)
        ax.set_yticks(range(len(ps))); ax.set_yticklabels([NAMES[p].replace("\\textsc{Retrospect}", "RETROSPECT") for p in ps], fontsize=6); ax.invert_yaxis()
        ax.set_xlim(0, 100); ax.set_title({"Mixed": "MLP, mixed", "Stress": "MLP, weak-gateway stress", "CnnMixed": "CNN, mixed", "CnnStress": "CNN, weak-gateway stress"}[fam], fontsize=8)
    for ax in axs[1]: ax.set_xlabel("functions meeting their p99 objective (%)")
    fig.tight_layout(); fig.savefig(os.path.join(FIG, fname)); plt.close(fig)
place_fig(["Mixed", "Stress", "CnnMixed", "CnnStress"], "fig_place.pdf")
v1 = load("place_v1.jsonl")
if v1:
    ac = [r for r in v1 if r["policy"] == "accel"]
    if ac:
        M("accelOldPct", 100 * np.mean([r["p99_met"] for r in ac]), "{:.0f}")
        M("accelOldFailed", 100 * sum(r["errors"] + r["dropped"] for r in ac) / max(1, sum(r["ok"] + r["errors"] + r["dropped"] for r in ac)), "{:.1f}")
# prediction accuracy, split by binding kind
pr = [r for r in allrows if r["pred_p99_ms"] > 0 and r["p99_ms"] is not None and r["p99_ms"] == r["p99_ms"] and r["dropped"] == 0 and r["errors"] == 0 and r["policy"] in ("ours", "ours-local", "local", "greedy", "accel-fit", "random")]
if len(pr) > 5:
    pa = np.array([(r["pred_p99_ms"], r["p99_ms"], r["binding"].startswith("remote")) for r in pr], dtype=float)
    rho = stats.spearmanr(pa[:, 0], pa[:, 1]).correlation
    M("predN", len(pa), "{:d}"); M("predSpearman", rho, "{:.2f}")
    for name, sel in (("Loc", pa[:, 2] == 0), ("Rem", pa[:, 2] == 1)):
        x = pa[sel]
        if len(x) > 3:
            q = x[:, 1] / x[:, 0]
            M(f"pred{name}N", len(x), "{:d}"); M(f"pred{name}MedRatio", np.median(q), "{:.2f}"); M(f"pred{name}NinetyRatio", np.percentile(q, 90), "{:.1f}")
            M(f"pred{name}Within", 100 * np.mean((q > 0.5) & (q < 2)), "{:.0f}"); M(f"pred{name}Under", 100 * np.mean(x[:, 0] < x[:, 1]), "{:.0f}")
    fig, ax = plt.subplots(figsize=(3.4, 2.6))
    ax.scatter(pa[pa[:, 2] == 0, 0], pa[pa[:, 2] == 0, 1], s=6, color=C[0], alpha=0.6, lw=0, label="local binding")
    ax.scatter(pa[pa[:, 2] == 1, 0], pa[pa[:, 2] == 1, 1], s=6, color=C[1], alpha=0.7, lw=0, label="remote binding")
    lim = [min(pa[:, :2].min(), 0.1), pa[:, :2].max() * 1.3]; ax.plot(lim, lim, color="#555", lw=0.6); ax.set_xscale("log"); ax.set_yscale("log")
    ax.set_xlabel("predicted p99 (ms)"); ax.set_ylabel("measured p99 (ms)"); ax.legend(fontsize=6, loc="upper left"); fig.savefig(os.path.join(FIG, "fig_pred.pdf")); plt.close(fig)

# ------------------------------------------------------------------ feedback planner (online correction of remote predictions)
for fam, fn in (("Mixed", "place_fb_mixed.jsonl"), ("Stress", "place_fb_stress.jsonl")):
    fb = load(fn)
    if not fb: continue
    by = collections.defaultdict(lambda: collections.defaultdict(list))
    for r in fb: by[r["policy"]][r["scenario"]].append(r)
    full = [sc for sc in sorted(set(r["scenario"] for r in fb)) if all(sc in by[p] for p in ("ours", "ours-fb", "local"))]
    M(f"fb{fam}Scen", len(full), "{:d}")
    fr = {p: [np.mean([a["p99_met"] for a in by[p][sc]]) for sc in full] for p in ("ours", "ours-fb", "local")}
    for p, tag in (("ours", "Ours"), ("ours-fb", "Fb"), ("local", "Local")): M(f"fb{fam}{tag}Pct", 100 * np.mean(fr[p]), "{:.1f}")
    for a_, b_, tag in (("ours-fb", "ours", "FbOurs"), ("ours-fb", "local", "FbLocal"), ("ours", "local", "OursLocal")):
        d = np.array(fr[a_]) - np.array(fr[b_])
        try: pv = stats.wilcoxon(d).pvalue if np.any(d != 0) else 1.0
        except ValueError: pv = 1.0
        M(f"fb{fam}D{tag}", 100 * np.mean(d), "{:+.1f}"); M(f"fb{fam}P{tag}", pv, "{:.3f}")
    for p, tag in (("ours", "Ours"), ("ours-fb", "Fb")):
        q = [r["p99_ms"] / r["pred_p99_ms"] for r in fb if r["policy"] == p and r["binding"].startswith("remote") and r["pred_p99_ms"] > 0 and r["p99_ms"] == r["p99_ms"] and r["p99_ms"] is not None and r["errors"] == 0 and r["dropped"] == 0]
        if len(q) > 3: M(f"fb{fam}{tag}RemRatio", float(np.median(q)), "{:.2f}"); M(f"fb{fam}{tag}RemN", len(q), "{:d}")
        fails = [r for r in fb if r["policy"] == p and r["binding"].startswith("remote")]
        if fails: M(f"fb{fam}{tag}RemMet", 100 * np.mean([r["p99_met"] for r in fails]), "{:.0f}")

# ------------------------------------------------------------------ CNN engine table (open loop)
po = [r for r in load("profile_open.jsonl") if r["model"].startswith("cnn")]
if po:
    tt = {}
    for r in po: tt[(r["node"], r["backend"], r["model"])] = r["p50_us"] / 1e3
    rows = [("rpi4", "litert", "Pi 4, LiteRT"), ("rpi4", "r2q", "Pi 4, kernel"), ("vf2", "r2q", "VF2, kernel"), ("coral", "tpu", "Coral, TPU"), ("coral", "r2q", "Coral, kernel")]
    ms = ["cnn8", "cnn16", "cnn32", "cnn64", "cnn128"]
    with open(os.path.join(GEN, "tab_cnn.tex"), "w") as f:
        f.write("\\begin{tabular}{@{}lrrrrr@{}}\\toprule\nEngine & $c{=}8$ & 16 & 32 & 64 & 128\\\\\\midrule\n")
        for n, b, lab in rows: f.write(lab + " & " + " & ".join(("%.1f" % tt[(n, b, m)]) if (n, b, m) in tt else "--" for m in ms) + "\\\\\n")
        f.write("\\bottomrule\\end{tabular}\n")
    if all(k in tt for k in (("vf2", "r2q", "cnn128"), ("rpi4", "litert", "cnn128"), ("coral", "tpu", "cnn128"))):
        M("cnnVfOverTpuX", tt[("vf2", "r2q", "cnn128")] / tt[("coral", "tpu", "cnn128")], "{:.0f}"); M("cnnVfFourMs", tt[("vf2", "r2q", "cnn128")], "{:.0f}")
        M("cnnTpuMs", tt[("coral", "tpu", "cnn128")], "{:.1f}"); M("cnnLitertMs", tt[("rpi4", "litert", "cnn128")], "{:.1f}")
        M("cnnCoralCpuOverTpuX", tt[("coral", "r2q", "cnn128")] / tt[("coral", "tpu", "cnn128")], "{:.0f}")

# ------------------------------------------------------------------ repetitions and the load-aware baseline
RP = ["ours", "local", "least-loaded", "greedy"]; RT = {"ours": "Ours", "local": "Local", "least-loaded": "LL", "greedy": "Greedy"}
for fam, tag in (("mixed", "Mixed"), ("stress", "Stress")):
    reps = [load(f"rep{k}_{fam}.jsonl") for k in (1, 2, 3)]
    reps = [r for r in reps if r]
    if len(reps) < 2: continue
    M(f"rep{tag}N", len(reps), "{:d}")
    perrep = {p: [] for p in RP}; scen_by = {p: collections.defaultdict(list) for p in RP}; keyed = []
    for rows in reps:
        by = collections.defaultdict(lambda: collections.defaultdict(list))
        for r in rows: by[r["policy"]][r["scenario"]].append(r)
        sc = sorted(set.intersection(*[set(by[p]) for p in RP if p in by]))
        for p in RP:
            if p in by: perrep[p].append(100 * np.mean([np.mean([a["p99_met"] for a in by[p][s_]]) for s_ in sc]))
            for s_ in sc: scen_by[p][s_].append(np.mean([a["p99_met"] for a in by[p][s_]]))
        keyed.append({(r["policy"], r["scenario"], r["app"]): r["p99_met"] for r in rows})
    for p in RP:
        if perrep[p]: M(f"rep{tag}{RT[p]}Mean", float(np.mean(perrep[p])), "{:.1f}"); M(f"rep{tag}{RT[p]}Sd", float(np.std(perrep[p], ddof=1)) if len(perrep[p]) > 1 else 0.0, "{:.1f}")
    # per-function agreement between repetitions (same policy, same scenario, same function, same binding)
    agree = [];
    for i in range(len(keyed)):
        for j in range(i + 1, len(keyed)):
            for k, v in keyed[i].items():
                if k in keyed[j]: agree.append(v == keyed[j][k])
    M(f"rep{tag}Agree", 100 * np.mean(agree), "{:.0f}")
    # paired tests on rep-averaged scenario fractions, Holm-corrected within the family
    scs = sorted(set.intersection(*[set(scen_by[p]) for p in RP]))
    mean_fr = {p: np.array([np.mean(scen_by[p][s_]) for s_ in scs]) for p in RP}
    pv = {}
    for p in RP[1:]:
        d = mean_fr["ours"] - mean_fr[p]
        try: pv[p] = float(stats.wilcoxon(d).pvalue) if np.any(d != 0) else 1.0
        except ValueError: pv[p] = 1.0
        M(f"rep{tag}D{RT[p]}", 100 * float(np.mean(d)), "{:+.1f}")
    order = sorted(pv, key=lambda k: pv[k]); run = 0.0
    for i_, k in enumerate(order):
        run = max(run, min(1.0, (len(order) - i_) * pv[k])); M(f"rep{tag}H{RT[k]}", run, "{:.3f}")
    M(f"rep{tag}Scen", len(scs), "{:d}")

# ------------------------------------------------------------------ crowd family (designed after the repetitions, post hoc)
cw = load("place_crowd.jsonl")
if cw:
    by = collections.defaultdict(lambda: collections.defaultdict(list))
    for r in cw: by[r["policy"]][r["scenario"]].append(r)
    pl_ = ["ours", "least-loaded", "ours-local", "local", "greedy"]
    sc = sorted(set.intersection(*[set(by[p]) for p in pl_]))
    fr = {p: np.array([np.mean([a["p99_met"] for a in by[p][s_]]) for s_ in sc]) for p in pl_}
    TG = {"ours": "Ours", "least-loaded": "LL", "ours-local": "OursLocal", "local": "Local", "greedy": "Greedy"}
    M("crowdScen", len(sc), "{:d}")
    for p in pl_: M(f"crowd{TG[p]}Pct", 100 * fr[p].mean(), "{:.1f}")
    pv = {}
    for p in pl_[1:]:
        d = fr["ours"] - fr[p]
        try: pv[p] = float(stats.wilcoxon(d).pvalue) if np.any(d != 0) else 1.0
        except ValueError: pv[p] = 1.0
        M(f"crowdD{TG[p]}", 100 * d.mean(), "{:+.1f}"); M(f"crowdWins{TG[p]}", int((d > 0).sum()), "{:d}"); M(f"crowdLoss{TG[p]}", int((d < 0).sum()), "{:d}")
    order = sorted(pv, key=lambda k: pv[k]); run = 0.0
    for i_, k in enumerate(order):
        run = max(run, min(1.0, (len(order) - i_) * pv[k])); M(f"crowdH{TG[k]}", run, "{:.3f}")

# crowd: confirmatory sample (new seed, 30 scenarios) and pooled analysis
c1, c2 = load("place_crowd.jsonl"), load("place_crowd2.jsonl")
if c1 and c2:
    def frac(rows, tag):
        by = collections.defaultdict(lambda: collections.defaultdict(list))
        for r in rows: by[r["policy"]][(tag, r["scenario"])].append(r)
        return by
    def cmp(sets, name):
        by = collections.defaultdict(dict)
        for rows, tag in sets:
            for p, d in frac(rows, tag).items(): by[p].update(d)
        pols = ["ours", "least-loaded", "local"]
        sc = sorted(set.intersection(*[set(by[p]) for p in pols]))
        fr = {p: np.array([np.mean([a["p99_met"] for a in by[p][s_]]) for s_ in sc]) for p in pols}
        M(f"{name}Scen", len(sc), "{:d}")
        pv = {}
        for p, t_ in (("least-loaded", "LL"), ("local", "Local")):
            d = fr["ours"] - fr[p]
            pv[t_] = float(stats.wilcoxon(d).pvalue) if np.any(d != 0) else 1.0
            M(f"{name}D{t_}", 100 * d.mean(), "{:+.1f}"); M(f"{name}Win{t_}", int((d > 0).sum()), "{:d}"); M(f"{name}Loss{t_}", int((d < 0).sum()), "{:d}")
        for p, t_ in (("ours", "Ours"), ("least-loaded", "LL"), ("local", "Local")): M(f"{name}{t_}Pct", 100 * fr[p].mean(), "{:.1f}")
        order = sorted(pv, key=lambda k: pv[k]); run = 0.0
        for i_, k in enumerate(order):
            run = max(run, min(1.0, (len(order) - i_) * pv[k])); M(f"{name}H{k}", run, "{:.3f}")
    cmp([(c2, "b")], "crowdConf"); cmp([(c1, "a"), (c2, "b")], "crowdPool")
    c3 = load("place_crowd3.jsonl")
    if c3:
        # second confirmation (rebooted testbed, fresh seed, 40 scenarios) and the pool of all three samples
        cmp([(c3, "c")], "crowdConfB"); cmp([(c1, "a"), (c2, "b"), (c3, "c")], "crowdPoolAll")

# ------------------------------------------------------------------ FPGA engine through the agents (scripts/profile_fpga.py)
fa = load("fpga_agent.jsonl")
if fa:
    last = {}
    for r in fa: last[(r["node"], r["backend"], r["model"])] = r           # latest measurement of each case
    W = {"mlp64": "SixtyFour", "mlp128": "OneTwentyEight", "mlp256": "TwoFiftySix", "mlp512": "FiveTwelve"}
    for (node, be, m), r in last.items():
        if node == "vf2" and be == "fpga" and m in W:
            M(f"fpgaAgent{W[m]}", r["p50_us"] / 1e3, "{:.2f}"); M(f"fpgaAgentPnn{W[m]}", r["p99_us"] / 1e3, "{:.2f}")
        if node == "rpi4" and be == "remote:vf2:fpga" and m == "mlp256":
            M("fpgaPeerMed", r["p50_us"] / 1e3, "{:.1f}"); M("fpgaPeerPnn", r["p99_us"] / 1e3, "{:.1f}")

# ------------------------------------------------------------------ planner quality / scale
pq = load("planner.jsonl")
if pq:
    for r in pq:
        if r["kind"] == "optimality":
            M("planOptPct", 100 * r["optimal"] / r["scenarios"], "{:.1f}"); M("planOptN", r["scenarios"], "{:d}"); M("planFewer", r["fewer_satisfied"], "{:d}")
    sc = [r for r in pq if r["kind"] == "scale"]
    if sc:
        big = sc[-1]; M("planBigMs", big["plan_ms"], "{:.0f}"); M("planBigF", big["functions"], "{:d}"); M("planBigN", big["nodes"], "{:d}")
        mid = [r for r in sc if r["functions"] == 24][0]; M("planMidMs", mid["plan_ms"], "{:.1f}")

# ------------------------------------------------------------------ cold start / footprint (rpi4)
cb = load("container_bench.jsonl")
if cb:
    dk = [r["total_ms"] for r in cb if r.get("kind") == "docker"]; npy = [r["total_ms"] for r in cb if r.get("kind") == "native-python"]
    M("dockerColdMs", float(np.median(dk)), "{:.0f}"); M("nativePyColdMs", float(np.median(npy)), "{:.0f}")
    im = [r["image_size"] for r in cb if "image_size" in r]
    if im: M("imageMB", im[0].replace("MB", ""), "{}")
wd = None
if os.path.exists(os.path.join(D, "wasm_deploy_rpi4.json")): wd = json.load(open(os.path.join(D, "wasm_deploy_rpi4.json")))
if wd: M("wasmDeployMs", wd["stage_ms"] + wd["health_ms"] + wd["commit_ms"], "{:.0f}"); M("wasmCompileMs", wd["stage_ms"], "{:.0f}")
wc = load("wasm_cold.jsonl")
for r in wc:
    if r.get("mode") == "fresh-instance-per-request": M("wasmFreshUs", r["p50_us"], "{:.0f}")
    if r.get("mode") == "reused-instance": M("wasmWarmUs", r["p50_us"], "{:.0f}")
    if r.get("artifact") == "g-nn.wasm": M("wasmKB", r["bytes"] / 1000, "{:.0f}")
    if r.get("artifact") == "mlp256.tflite": M("modelKB", r["bytes"] / 1000, "{:.0f}")
    if "kb" in r: M("agentRssMB", r["kb"] / 1000, "{:.0f}")

# ------------------------------------------------------------------ write macros
def esc(name): return "".join(c for c in name if c.isalpha())
with open(os.path.join(GEN, "macros.tex"), "w") as f:
    for k, v in sorted(macros.items()): f.write("\\newcommand{\\%s}{%s}\n" % (esc(k), v))
print(len(macros), "macros")
