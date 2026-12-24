#!/usr/bin/env python3
"""All result tables of the paper, from data/*.jsonl -> paper/generated/tab_*.tex (numbers live in tables, not in the prose)."""
import json, os, collections, math
import numpy as np
from scipy import stats
# Per-scenario differences are differences of fractions (k/n); floating-point noise would break ties that are exact,
# so scipy would rank them as distinct and skip its tie correction. Round before ranking.
_wilcoxon_raw = stats.wilcoxon
def _wilcoxon_ties(x, *a, **k):
    import numpy as _np
    return _wilcoxon_raw(_np.round(_np.asarray(x, dtype=float), 9), *a, **k)
stats.wilcoxon = _wilcoxon_ties
R = os.path.dirname(os.path.dirname(os.path.abspath(__file__))); D = os.path.join(R, "data"); G = os.path.join(os.environ.get("PAPER_DIR") or next((d for d in (os.path.join(R, "paper"), os.path.join(R, "..", "paper")) if os.path.isdir(d)), os.path.join(R, "paper")), "generated")
def load(f):
    p = os.path.join(D, f); return [json.loads(l) for l in open(p)] if os.path.exists(p) else []
def put(name, body): open(os.path.join(G, name), "w").write(body)
def w(m): return int(m.replace("mlp", ""))

# ---------------------------------------------------------------- engines (back-to-back) and duty cycling
prof = [r for r in load("profile.jsonl") if r["model"].startswith("mlp") and not r["backend"].startswith("remote")]
T = {(r["node"], r["backend"], w(r["model"])): r for r in prof}
op = {(r["node"], r["backend"], w(r["model"])): r for r in load("profile_open.jsonl") if r["model"].startswith("mlp")}
ENG = [("rpi4", "litert", "Pi 4, LiteRT"), ("rpi4", "r2q", "Pi 4, kernel"), ("vf2", "r2q", "VF2, kernel"), ("coral", "tpu", "Coral, TPU"), ("coral", "r2q", "Coral, kernel")]
def f(x): return "%.2f" % x if x < 10 else ("%.1f" % x if x < 100 else "%.0f" % x)
if T:
    ws = [256, 1024, 2048, 4096]
    rows = ["\\begin{tabular}{@{}lrrrr@{}}\\toprule", "Engine & $w{=}256$ & 1024 & 2048 & 4096\\\\\\midrule"]
    for n, b, lab in ENG:
        rows.append(lab + " & " + " & ".join(f(T[(n, b, x)]["svc_p50_us"] / 1e3) if (n, b, x) in T else "--" for x in ws) + "\\\\")
    rows.append("\\bottomrule\\end{tabular}"); put("tab_engines.tex", "\n".join(rows) + "\n")
    rows = ["\\begin{tabular}{@{}lrrrrr@{}}\\toprule", " & \\multicolumn{2}{c}{Median ($\\mu$s)} & \\multicolumn{2}{c}{$p_{99}$ ($\\mu$s)} & \\\\ Engine ($w{=}64$) & b2b & open & b2b & open & factor\\\\\\midrule"]
    for n, b, lab in ENG:
        if (n, b, 64) in T and (n, b, 64) in op:
            a, o = T[(n, b, 64)], op[(n, b, 64)]
            rows.append(f"{lab} & {a['p50_us']:.0f} & {o['p50_us']:.0f} & {a['p99_us']:.0f} & {o['p99_us']:.0f} & {o['p99_us']/a['p99_us']:.1f}$\\times$\\\\")
    rows.append("\\bottomrule\\end{tabular}"); put("tab_duty.tex", "\n".join(rows) + "\n")
    # all widths: ratio of the open-loop to the back-to-back p99 of the call latency
    wa = [64, 128, 256, 512, 1024, 2048, 4096]
    rows = ["\\begin{tabular}{@{}l" + "r" * len(wa) + "@{}}\\toprule", "Engine & " + " & ".join(str(x) for x in wa) + "\\\\\\midrule"]
    for n, b, lab in ENG:
        rows.append(lab + " & " + " & ".join(("%.1f" % (op[(n, b, x)]["p99_us"] / T[(n, b, x)]["p99_us"])) if (n, b, x) in T and (n, b, x) in op else "--" for x in wa) + "\\\\")
    rows.append("\\bottomrule\\end{tabular}"); put("tab_duty_all.tex", "\n".join(rows) + "\n")

# ---------------------------------------------------------------- fidelity of LiteRT / TPU vs the bit-exact kernel
if prof:
    rows = ["\\begin{tabular}{@{}lrrrrrr@{}}\\toprule", "Engine & $w{=}64$ & 256 & 1024 & 2048 & 4096 & max.\\\\\\midrule"]
    for b, lab in (("litert", "LiteRT"), ("tpu", "Edge TPU")):
        xs = {x: [r["mismatch_frac"] for r in prof if r["backend"] == b and w(r["model"]) == x] for x in (64, 256, 1024, 2048, 4096)}
        mx = max([r["max_diff"] for r in prof if r["backend"] == b] or [0])
        rows.append(lab + " & " + " & ".join("%.0f\\%%" % (100 * np.mean(xs[x])) if xs[x] else "--" for x in (64, 256, 1024, 2048, 4096)) + f" & {mx}\\\\")
    rows.append("\\bottomrule\\end{tabular}"); put("tab_fidelity.tex", "\n".join(rows) + "\n")

# ---------------------------------------------------------------- placement campaigns
POL = [("ours", "Planner"), ("ours-local", "Planner, local only"), ("ours-noq", "Planner, no queueing"), ("ours-nonet", "Planner, no network"),
       ("least-loaded", "Load-aware heuristic"), ("local", "Always local"), ("accel-fit", "Offload if TPU fits"), ("greedy", "Fastest idle engine"), ("random", "Random")]
FAMS = [("MLP-M", ["place_mixed.jsonl"]), ("MLP-S", ["place_stress.jsonl"]), ("CNN-M", ["place_cnn_mixed.jsonl"]), ("CNN-S", ["place_cnn_stress.jsonl"]),
        ("Crowd", ["place_crowd.jsonl", "place_crowd2.jsonl", "place_crowd3.jsonl"]),
        ("MLP mixed, repeated", ["rep1_mixed.jsonl", "rep2_mixed.jsonl", "rep3_mixed.jsonl"]), ("MLP stress, repeated", ["rep1_stress.jsonl", "rep2_stress.jsonl", "rep3_stress.jsonl"])]
def fam_data(files):
    by = collections.defaultdict(lambda: collections.defaultdict(list)); n_runs = len(files)
    for k, fn in enumerate(files):
        for r in load(fn): by[r["policy"]][(k, r["scenario"])].append(r)
    return by
def per_scen(by, pol, scs): return np.array([np.mean([a["p99_met"] for a in by[pol][s]]) for s in scs])
def common(by, pols):
    pols = [p for p in pols if p in by]
    return sorted(set.intersection(*[set(by[p]) for p in pols])) if pols else []
STAT = {}
for name, files in FAMS:
    by = fam_data(files)
    if not by: continue
    # scenarios on which the three policies shared by every family were all run (so that policies are compared on identical scenarios)
    pols_here = [p for p, _ in POL if p in by]
    scs = common(by, pols_here)
    STAT[name] = dict(by=by, scs=scs, pols=pols_here, mean={p: 100 * per_scen(by, p, scs).mean() for p in pols_here},
                      sd=None)
def holm(pv):
    order = sorted(pv, key=lambda k: pv[k]); out = {}; run = 0.0
    for i, k in enumerate(order): run = max(run, min(1.0, (len(order) - i) * pv[k])); out[k] = run
    return out
main = ["MLP-M", "MLP-S", "CNN-M", "CNN-S"]
rows = ["\\begin{tabular}{@{}l" + "r" * len(main) + "@{}}\\toprule", "Policy & " + " & ".join(main) + "\\\\\\midrule"]
for p, lab in POL:
    if not any(p in STAT[m]["mean"] for m in main if m in STAT): continue
    cells = [("%.1f" % STAT[m]["mean"][p]) if m in STAT and p in STAT[m]["mean"] else "--" for m in main]
    if p == "ours": cells = ["\\textbf{%s}" % c for c in cells]; lab = "\\textbf{%s}" % lab
    rows.append(lab + " & " + " & ".join(cells) + "\\\\")
    if p == "ours":   # percentile bootstrap interval over scenarios, as in the methods
        ci = []
        for m in main:
            if m not in STAT: ci.append("--"); continue
            v = per_scen(STAT[m]["by"], p, STAT[m]["scs"]); rng = np.random.default_rng(0)
            bs = [100 * rng.choice(v, len(v)).mean() for _ in range(2000)]
            ci.append("[%.0f, %.0f]" % (np.percentile(bs, 2.5), np.percentile(bs, 97.5)))
        rows.append("\\quad 95\\,\\% CI & " + " & ".join("{\\scriptsize %s}" % c for c in ci) + "\\\\")
rows.append("\\midrule Scenarios & " + " & ".join(str(len(STAT[m]["scs"])) if m in STAT else "--" for m in main) + "\\\\")
rows.append("\\bottomrule\\end{tabular}"); put("tab_place_main.tex", "\n".join(rows) + "\n")
# paired differences of the planner to each baseline, Holm-corrected within a family
cols = main + ["Crowd"]
rows = ["\\begin{tabular}{@{}l" + "r" * len(cols) + "@{}}\\toprule", "Planner minus & " + " & ".join(cols) + "\\\\\\midrule"]
cache = {}; DIFF_ROWS = []
for m in cols:
    if m not in STAT: continue
    S = STAT[m]; pv = {}; dd = {}
    for p in S["pols"]:
        if p == "ours": continue
        if m == "Crowd" and p not in ("least-loaded", "local"): continue   # only the baselines run in every crowd sample
        scs = common(S["by"], ["ours", p]); d = per_scen(S["by"], "ours", scs) - per_scen(S["by"], p, scs)
        try: pv[p] = float(stats.wilcoxon(d).pvalue) if np.any(d != 0) else 1.0
        except ValueError: pv[p] = 1.0
        dd[p] = 100 * d.mean()
    hp = holm(pv); cache[m] = (dd, hp)
for p, lab in POL:
    if p == "ours": continue
    cells = []
    for m in cols:
        if m in cache and p in cache[m][0]:
            d, h = cache[m][0][p], cache[m][1][p]
            c = "%+.1f" % d; c = c + "$^{*}$" if h < 0.05 else c
            cells.append(c)
        else: cells.append("--")
    DIFF_ROWS.append((p, lab, cells))
DIFF_HEAD = rows
# main table again, with the Holm-corrected significance of each baseline against the planner (Wilcoxon, paired by scenario),
# and the pre-registered crowd sample (PREREG H1: one-sided Wilcoxon, Holm over the two baselines)
cp = fam_data(["v3/place_crowd4.jsonl"]); PR = None
if cp and "ours" in cp:
    pr_pols = [p for p in ("ours", "least-loaded", "local") if p in cp]; scs = common(cp, pr_pols)
    mean = {p: 100 * per_scen(cp, p, scs).mean() for p in pr_pols}; pv = {}
    for p in pr_pols[1:]:
        d = per_scen(cp, "ours", scs) - per_scen(cp, p, scs); pv[p] = float(stats.wilcoxon(d, alternative="greater").pvalue) if np.any(d != 0) else 1.0
    PR = dict(by=cp, scs=scs, mean=mean, holm=holm(pv))
# the diff table, with the pre-registered crowd sample as its own column (paired differences, one-sided, Holm over two)
DIFF_HEAD[1] = DIFF_HEAD[1].replace("\\\\\\midrule", (" & Crowd$^{\\dagger}$" if PR else "") + "\\\\\\midrule")
DIFF_HEAD[0] = "\\begin{tabular}{@{}l" + "r" * (len(main) + 1 + (1 if PR else 0)) + "@{}}\\toprule"
for p, lab, cells in DIFF_ROWS:
    if PR:
        if p in PR["holm"]:
            d = 100 * (per_scen(cp, "ours", PR["scs"]) - per_scen(cp, p, PR["scs"])).mean()
            cells = cells + ["%+.1f" % d + ("$^{*}$" if PR["holm"][p] < 0.05 else "")]
        else: cells = cells + ["--"]
    if any(c != "--" for c in cells): DIFF_HEAD.append(lab + " & " + " & ".join(cells) + "\\\\")
DIFF_HEAD.append("\\bottomrule\\end{tabular}"); put("tab_place_diff.tex", "\n".join(DIFF_HEAD) + "\n")
cols = main + (["Crowd$^{\\dagger}$"] if PR else [])
def cell(m, p):
    if m.startswith("Crowd"):
        if p not in PR["mean"]: return "--"
        c = "%.1f" % PR["mean"][p]
        return c + ("$^{*}$" if p != "ours" and PR["holm"][p] < 0.05 else "")
    if m in STAT and p in STAT[m]["mean"]:
        c = "%.1f" % STAT[m]["mean"][p]
        return c + ("$^{*}$" if p != "ours" and m in cache and p in cache[m][1] and cache[m][1][p] < 0.05 else "")
    return "--"
rows = ["\\begin{tabular}{@{}l" + "r" * len(cols) + "@{}}\\toprule", "Policy & " + " & ".join(cols) + "\\\\\\midrule"]
for p, lab in POL:
    cells = [cell(m, p) for m in cols]
    if all(c == "--" for c in cells) and p != "least-loaded": continue
    if p == "ours": cells = ["\\textbf{%s}" % c for c in cells]; lab = "\\textbf{%s}" % lab
    rows.append(lab + " & " + " & ".join(cells) + "\\\\")
    if p == "ours":
        ci = []
        for m in cols:
            if m.startswith("Crowd"): v = per_scen(PR["by"], "ours", PR["scs"])
            elif m in STAT: v = per_scen(STAT[m]["by"], p, STAT[m]["scs"])
            else: ci.append("--"); continue
            rng = np.random.default_rng(0); bs = [100 * rng.choice(v, len(v)).mean() for _ in range(2000)]
            ci.append("[%.0f, %.0f]" % (np.percentile(bs, 2.5), np.percentile(bs, 97.5)))
        rows.append("\\quad 95\\,\\% CI & " + " & ".join("{\\scriptsize %s}" % c for c in ci) + "\\\\")
rows.append("\\midrule Scenarios & " + " & ".join((str(len(PR["scs"])) if m.startswith("Crowd") else (str(len(STAT[m]["scs"])) if m in STAT else "--")) for m in cols) + "\\\\")
rows.append("\\bottomrule\\end{tabular}"); put("tab_place_main.tex", "\n".join(rows) + "\n")
# repeated scenarios and crowd: mean (sd across repetitions) for the policies shared
def rep_stats(files, scen_limit=None):
    out = collections.defaultdict(list)
    for fn in files:
        by = fam_data([fn]); pols = [p for p in ("ours", "least-loaded", "local", "greedy") if p in by]
        scs = common(by, pols)
        for p in pols: out[p].append(100 * per_scen(by, p, scs).mean())
    return out
RM = rep_stats(["rep1_mixed.jsonl", "rep2_mixed.jsonl", "rep3_mixed.jsonl"]); RS = rep_stats(["rep1_stress.jsonl", "rep2_stress.jsonl", "rep3_stress.jsonl"])
CR = STAT.get("Crowd")
rows = ["\\begin{tabular}{@{}lrrr@{}}\\toprule", " & MLP-M ($\\times3$) & MLP-S ($\\times3$) & Crowd\\\\\\midrule"]
for p, lab in [("ours", "Planner"), ("least-loaded", "Load-aware heuristic"), ("local", "Always local"), ("greedy", "Fastest idle engine")]:
    cm = "%.1f $\\pm$ %.1f" % (np.mean(RM[p]), np.std(RM[p], ddof=1)) if p in RM and len(RM[p]) > 1 else "--"
    cs = "%.1f $\\pm$ %.1f" % (np.mean(RS[p]), np.std(RS[p], ddof=1)) if p in RS and len(RS[p]) > 1 else "--"
    cc = ""
    if CR:
        scs3 = common(CR["by"], ["ours", "least-loaded", "local"]); cc = "%.1f" % (100 * per_scen(CR["by"], p, scs3).mean()) if p in CR["by"] and p != "greedy" else "--"
    rows.append(lab + " & " + cm + " & " + cs + " & " + cc + "\\\\")
if CR: rows.append("\\midrule Scenarios & 10 & 10 & %d\\\\" % len(common(CR["by"], ["ours", "least-loaded", "local"])))
rows.append("\\bottomrule\\end{tabular}"); put("tab_place_reps.tex", "\n".join(rows) + "\n")

# ---------------------------------------------------------------- prediction accuracy
allrows = []
for _, files in FAMS[:4]:
    for fn in files: allrows += load(fn)
pr = [r for r in allrows if r["pred_p99_ms"] > 0 and r["p99_ms"] is not None and r["p99_ms"] == r["p99_ms"] and r["dropped"] == 0 and r["errors"] == 0 and r["policy"] in ("ours", "ours-local", "local", "greedy", "accel-fit", "random")]
if pr:
    rows = ["\\begin{tabular}{@{}lrrrr@{}}\\toprule", "Binding & Runs & Median & Within $2\\times$ (\\%) & P90\\\\\\midrule"]
    for lab, sel in (("Local engine", lambda r: not r["binding"].startswith("remote")), ("Remote engine", lambda r: r["binding"].startswith("remote"))):
        q = np.array([r["p99_ms"] / r["pred_p99_ms"] for r in pr if sel(r)])
        rows.append(f"{lab} & {len(q)} & {np.median(q):.2f} & {100*np.mean((q>0.5)&(q<2)):.0f} & {np.percentile(q,90):.1f}\\\\")
    rho = stats.spearmanr([r["pred_p99_ms"] for r in pr], [r["p99_ms"] for r in pr]).correlation
    rows.append(f"\\midrule All & {len(pr)} & \\multicolumn{{3}}{{l}}{{Spearman $\\rho={rho:.2f}$}}\\\\")
    rows.append("\\bottomrule\\end{tabular}"); put("tab_pred.tex", "\n".join(rows) + "\n")

# ---------------------------------------------------------------- failover
fo = load("failover.jsonl")
if fo:
    rows = ["\\begin{tabular}{@{}lrrrrr@{}}\\toprule", "Policy & Met (\\%) & Failed & $p_{99}$ (ms) & Rebind (s) & Return (s)\\\\\\midrule"]
    names = {"static-remote": "Static remote", "static-local": "Static local", "adaptive": "Adaptive"}
    for kind, kl in (("impair", "Link degradation"), ("partition", "Peer outage")):
        rows.append("\\multicolumn{6}{@{}l}{\\emph{%s}}\\\\" % kl)
        for pol in ("static-remote", "static-local", "adaptive"):
            rs = [r for r in fo if r["kind"] == kind and r["policy"] == pol]
            if not rs: continue
            # fault times as applied and logged: the experiment loop applies the scheduled fault and heal only between
            # controller steps, so in adaptive runs they can lag the schedule (by up to 3.8 s for the heal under degradation)
            fi = lambda r: next(e["t"] for e in r["events"] if e["ev"] == "fault_injected")
            fh = lambda r: next((e["t"] for e in r["events"] if e["ev"] == "fault_healed"), r["heal_at"])
            ps = []
            for r in rs:
                win = [s_ for s_ in r["series"] if fi(r) + 3 <= s_["s"] <= fh(r) - 1]
                fw = [s_["p99"] for s_ in win if s_["ok"] > 0 and s_["p99"] is not None and s_["p99"] == s_["p99"]]
                if len(fw) >= len(win) / 2: ps.append(np.median(fw))   # a p99 of the few completions of a dead binding is not a tail
            p99c = f"{np.median(ps):.0f}" if ps else "n/a"
            det = [[e for e in r["events"] if e["ev"] == "rebind"][0]["t"] - fi(r) for r in rs if pol == "adaptive" and any(e["ev"] == "rebind" for e in r["events"])]
            back = []
            for r in rs:
                if pol != "adaptive": continue
                bb = [e for e in r["events"] if e["ev"] in ("rebind", "rebind_back") and e["t"] > fh(r)]
                if bb: back.append(bb[0]["t"] - fh(r))
            rows.append(f"{names[pol]} & {100*np.mean([r['attain'] for r in rs]):.0f} & {np.mean([r['errors'] for r in rs]):.0f} & {p99c} & " + (f"{np.median(det):.1f}" if det else "--") + " & " + (f"{np.median(back):.1f}" if back else "--") + "\\\\")
        if kind == "impair": rows.append("\\midrule")
    rows.append("\\bottomrule\\end{tabular}"); put("tab_failover.tex", "\n".join(rows) + "\n")

# ---------------------------------------------------------------- robustness (crash injection, attacks)
cr, at = load("crash.jsonl"), load("attacks.jsonl")
if cr and at:
    rows = ["\\begin{tabular}{@{}lrrrr@{}}\\toprule", "Board & Crashes & Consistent & Checks & Passed\\\\\\midrule"]
    for d, lab in (("rpi4", "Pi 4"), ("vf2", "VisionFive 2"), ("coral", "Coral Mini")):
        c = [r for r in cr if r["dev"] == d]; a = [r for r in at if r["dev"] == d]
        rows.append(f"{lab} & {len(c)} & {sum(1 for r in c if r['consistent'] and r['app_runs'])} & {len(a)} & {sum(1 for r in a if r['pass'])}\\\\")
    rows.append("\\bottomrule\\end{tabular}"); put("tab_robust.tex", "\n".join(rows) + "\n")

# ---------------------------------------------------------------- attack checks (short names)
if at:
    short = [("rogue client", "Unpinned client certificate"), ("manifest signed by a rogue", "Manifest signed by another key"), ("signature from another domain", "Signature of another message type"),
             ("replay of an older", "Replay of an older manifest"), ("manifest pinned", "Manifest for another agent build"), ("blob modified", "Blob modified at rest"),
             ("enrolment with a wrong", "Wrong enrolment token"), ("attestation compared", "Modified binary detected by attestation"), ("attestation signature", "Attestation signed and fresh")]
    order = collections.OrderedDict()
    for r in at: order.setdefault(r["attack"], {})[r["dev"]] = r["pass"]
    rows = ["\\begin{tabular}{@{}lccc@{}}\\toprule", "Check & Pi 4 & VF2 & Coral\\\\\\midrule"]
    for a_, v in order.items():
        nm = [s_ for k_, s_ in short if a_.startswith(k_)]; nm = nm[0] if nm else a_
        rows.append(nm + " & " + " & ".join(("\\checkmark" if v[d] else "\\textbf{missed}") if d in v else "n/a" for d in ("rpi4", "vf2", "coral")) + "\\\\")
    rows.append("\\bottomrule\\end{tabular}"); put("tab_attacks.tex", "\n".join(rows) + "\n")

# ---------------------------------------------------------------- lightweight execution: deployment cost, cold start, footprint
cb = load("container_bench.jsonl"); wd = json.load(open(os.path.join(D, "wasm_deploy_rpi4.json"))) if os.path.exists(os.path.join(D, "wasm_deploy_rpi4.json")) else None
wc = load("wasm_cold.jsonl")
if cb and wd:
    dk = np.median([r["total_ms"] for r in cb if r.get("kind") == "docker"]); npy = np.median([r["total_ms"] for r in cb if r.get("kind") == "native-python"])
    im = [r["image_size"] for r in cb if "image_size" in r][0]
    fresh = [r for r in wc if r.get("mode") == "fresh-instance-per-request"][0]; warm = [r for r in wc if r.get("mode") == "reused-instance"][0]
    rows = ["\\begin{tabular}{@{}llr@{}}\\toprule", "Packaging & Quantity & Value\\\\\\midrule",
            "Wasm & Deployment & %.0f ms\\\\" % (wd["stage_ms"] + wd["health_ms"] + wd["commit_ms"]),
            " & Fresh-instance request & %.2f ms\\\\" % (fresh["p50_us"] / 1e3), " & Reused-instance request & %.2f ms\\\\" % (warm["p50_us"] / 1e3),
            " & Module size & 37 KB\\\\",
            "Container & Start to first result & %.2f s\\\\" % (dk / 1e3), " & Image size & %s\\\\" % im.replace("MB", " MB"),
            "Process & Start to first result & %.2f s\\\\" % (npy / 1e3), "\\bottomrule\\end{tabular}"]
    put("tab_deploy.tex", "\n".join(rows) + "\n")
cc = load("cpu_cost.jsonl")
if cc:
    rows = ["\\begin{tabular}{@{}llrrr@{}}\\toprule", "Network & Binding & Home (ms) & Peer (ms) & Total (ms)\\\\\\midrule"]
    seen = []
    for r in cc:
        k = (r["home"], r["model"], r["binding"])
        if k not in seen: seen.append(k)
    last = None
    for k in seen:
        if (k[0], k[1]) != last:
            if last is not None: rows.append("\\midrule")
            rows.append("\\multicolumn{5}{@{}l}{\\emph{%s, %s}}\\\\" % ({'rpi4': 'Pi 4', 'vf2': 'VisionFive 2'}[k[0]], k[1].replace('mlp', 'MLP-').replace('cnn', 'CNN-'))); last = (k[0], k[1])
        rs = [r for r in cc if (r["home"], r["model"], r["binding"]) == k]
        hm = np.median([1000 * max(r["cpu_s_home"], 0) / max(r["requests"], 1) for r in rs]); pm = np.median([1000 * r["cpu_s_peer"] / max(r["requests"], 1) for r in rs])
        bn = k[2].replace('local:r2q', 'local, built-in kernel').replace('local:litert', 'local, LiteRT').replace('remote:rpi4:litert', 'Pi 4 LiteRT').replace('remote:rpi4:r2q', 'Pi 4 built-in kernel')
        rows.append(f"& {bn} & {hm:.1f} & {pm:.1f} & {hm+pm:.1f}\\\\")
    rows.append("\\bottomrule\\end{tabular}"); put("tab_cpu.tex", "\n".join(rows) + "\n")

# ---------------------------------------------------------------- planner quality and scale
pq = load("planner.jsonl")
if pq:
    sc = [r for r in pq if r["kind"] == "scale"]
    rows = ["\\begin{tabular}{@{}rrr@{}}\\toprule", "Nodes & Functions & Planning time (ms)\\\\\\midrule"] + [f"{r['nodes']} & {r['functions']} & {r['plan_ms']:.1f}\\\\" for r in sc] + ["\\bottomrule\\end{tabular}"]
    put("tab_planscale.tex", "\n".join(rows) + "\n")
print("tables written")
