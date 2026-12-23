//! Profile-driven, queueing-aware binding selection for Wasm inference functions.
//! A binding says where the WASI-NN calls of a function execute: a local backend or a peer's backend.
use r2_core::proto::Binding;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct Entry {
    /// resource occupancy per call (open-loop median call time: engine + IPC), used as the queueing service time
    pub occ_us: f64,
    pub svc_us: f64,
    pub p50_us: f64,
    pub p99_us: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Tables {
    /// (node, backend-spec, model) -> idle call latency / engine service time. backend-spec is "r2q" or "remote:peer:backend"
    pub prof: HashMap<(String, String, String), Entry>,
    pub cores: HashMap<String, usize>,
    pub nodes: Vec<String>,
    /// (from, to) -> (p50, p99) round-trip of a minimal request over the pinned mTLS channel, microseconds
    pub rtt: HashMap<(String, String), (f64, f64)>,
    /// online correction of remote-call predictions per (home, peer), learned from observed/predicted ratios (feedback planner)
    pub net_scale: HashMap<(String, String), f64>,
}

impl Tables {
    pub fn load(profile_jsonl: &str, cores: &[(String, usize)]) -> Tables {
        let mut t = Tables::default();
        for l in std::fs::read_to_string(profile_jsonl).unwrap_or_default().lines() {
            let Ok(v): Result<Value, _> = serde_json::from_str(l) else { continue };
            let g = |k: &str| v[k].as_f64().unwrap_or(0.0);
            let key = (v["node"].as_str().unwrap().to_string(), v["backend"].as_str().unwrap().to_string(), v["model"].as_str().unwrap().to_string());
            t.prof.insert(key, Entry { occ_us: g("p50_us"), svc_us: g("svc_p50_us"), p50_us: g("p50_us"), p99_us: g("p99_us") });
        }
        // open-loop measurements (duty-cycled, as a deployed function sees the engine) replace the back-to-back ones
        for l in std::fs::read_to_string(profile_jsonl.replace("profile.jsonl", "profile_open.jsonl")).unwrap_or_default().lines() {
            let Ok(v): Result<Value, _> = serde_json::from_str(l) else { continue };
            let key = (v["node"].as_str().unwrap().to_string(), v["backend"].as_str().unwrap().to_string(), v["model"].as_str().unwrap().to_string());
            let g = |k: &str| v[k].as_f64().unwrap_or(0.0);
            if g("p50_us") > 0.0 {
                let e = t.prof.entry(key).or_default();
                e.p50_us = g("p50_us");
                e.p99_us = g("p99_us");
                e.occ_us = g("p50_us");
            }
        }
        for (n, c) in cores {
            t.cores.insert(n.clone(), *c);
            t.nodes.push(n.clone());
        }
        t
    }

    pub fn spec(b: &Binding) -> String {
        match b {
            Binding::Local { backend } => backend.clone(),
            Binding::Remote { peer, backend } => format!("remote:{peer}:{backend}"),
        }
    }

    /// resource (node, backend) that actually executes the engine for app homed on `home`
    pub fn resource(home: &str, b: &Binding) -> (String, String) {
        match b {
            Binding::Local { backend } => (home.to_string(), backend.clone()),
            Binding::Remote { peer, backend } => (peer.clone(), backend.clone()),
        }
    }

    /// servers of a resource: serial accelerators/workers = 1, native CPU engine = cores
    pub fn servers(&self, res: &(String, String)) -> usize {
        if res.1 == "r2q" { *self.cores.get(&res.0).unwrap_or(&1) } else { 1 }
    }

    /// candidate bindings for an app homed on `home`
    pub fn candidates(&self, home: &str, backends: &HashMap<String, Vec<String>>) -> Vec<Binding> {
        let mut c = vec![];
        for b in &backends[home] {
            c.push(Binding::Local { backend: b.clone() });
        }
        for n in &self.nodes {
            if n == home || !self.rtt.contains_key(&(home.to_string(), n.clone())) { continue; }
            for b in &backends[n] {
                c.push(Binding::Remote { peer: n.clone(), backend: b.clone() });
            }
        }
        c
    }
}

#[derive(Clone, Debug)]
pub struct AppReq {
    pub id: String,
    pub home: String,
    pub model: String,
    pub rate_hz: f64,
    pub slo_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Variant {
    Full,
    NoQueue,
    NoNet,
}

/// p99 (ms) of one function given the load of the resource that serves it. Pure function: the planner re-evaluates only the functions
/// whose resource changed when it moves one function.
pub fn pred_one(t: &Tables, a: &AppReq, b: &Binding, load: f64, v: Variant) -> f64 {
    let res = Tables::resource(&a.home, b);
    let Some(eng) = t.prof.get(&(res.0.clone(), res.1.clone(), a.model.clone())) else { return f64::INFINITY };
    let net99 = match b {
        Binding::Local { .. } => 0.0,
        Binding::Remote { peer, .. } => match t.rtt.get(&(a.home.clone(), peer.clone())) { Some(r) => r.1, None => return f64::INFINITY },
    };
    let mut base = eng.p99_us + net99;
    if let Binding::Remote { peer, .. } = b {
        base *= t.net_scale.get(&(a.home.clone(), peer.clone())).cloned().unwrap_or(1.0);
    }
    if v == Variant::NoNet {
        base = eng.p99_us;
    }
    if v == Variant::NoQueue {
        return base / 1e3;
    }
    let c = t.servers(&res) as f64;
    let rho = (load / c).min(10.0);
    let s = eng.occ_us;
    if rho >= 0.97 {
        // overloaded: finite but huge, ordered by service time and overload so that the planner still degrades gracefully
        return (base + s * 30.0 * (1.0 + 20.0 * (rho - 0.97))) / 1e3;
    }
    // Sakasegawa M/G/c approximation with deterministic-ish service (cv^2 ~ 0.1)
    let wq = if rho < 1e-6 { 0.0 } else { s * rho.powf(((2.0 * (c + 1.0)).sqrt()) - 1.0) / (c * (1.0 - rho)) * (1.0 + 0.1) / 2.0 };
    let wait99 = if rho > 0.01 { (wq / rho) * (rho / 0.01).ln().max(0.0) } else { 0.0 };
    (base + wait99) / 1e3
}

/// Engines that hold one model at a time (the FPGA engine reloads its weights over the serial link, 0.24-1.75 s):
/// two functions with different models must not share such a resource.
pub const SINGLE_MODEL: &[&str] = &["fpga"];

fn residency_conflict(apps: &[AppReq], asg: &[Binding], i: usize, nb: &Binding) -> bool {
    let rn = Tables::resource(&apps[i].home, nb);
    if !SINGLE_MODEL.contains(&rn.1.as_str()) { return false; }
    apps.iter().zip(asg).enumerate().any(|(j, (a, b))| j != i && Tables::resource(&a.home, b) == rn && a.model != apps[i].model)
}

/// replace bindings that break residency with the first (local) candidate, in function order
fn fix_residency(apps: &[AppReq], mut asg: Vec<Binding>, cands: &[Vec<Binding>]) -> Vec<Binding> {
    for i in 0..apps.len() {
        if residency_conflict(apps, &asg, i, &asg[i].clone()) {
            if let Some(c) = cands[i].iter().find(|c| !residency_conflict(apps, &asg, i, c)) { asg[i] = c.clone(); }
        }
    }
    asg
}

fn occ_load(t: &Tables, a: &AppReq, b: &Binding) -> f64 {
    let res = Tables::resource(&a.home, b);
    let s = t.prof.get(&(res.0, res.1, a.model.clone())).map(|e| e.occ_us).unwrap_or(f64::INFINITY);
    a.rate_hz * s * 1e-6
}

/// Predicted p99 sojourn (ms) of every app for a joint assignment; large finite values for overloaded resources.
pub fn predict(t: &Tables, apps: &[AppReq], asg: &[Binding], v: Variant) -> Vec<f64> {
    let mut load: HashMap<(String, String), f64> = HashMap::new();
    for (a, b) in apps.iter().zip(asg) {
        *load.entry(Tables::resource(&a.home, b)).or_insert(0.0) += occ_load(t, a, b);
    }
    apps.iter().zip(asg).map(|(a, b)| pred_one(t, a, b, load[&Tables::resource(&a.home, b)], v)).collect()
}

fn contrib(p: f64, slo: f64) -> (usize, f64) {
    ((p <= slo) as usize, (p / slo).min(50.0))
}

struct St<'a> {
    t: &'a Tables,
    apps: &'a [AppReq],
    v: Variant,
    asg: Vec<Binding>,
    load: HashMap<(String, String), f64>,
    members: HashMap<(String, String), Vec<usize>>,
    pred: Vec<f64>,
    ok: usize,
    slack: f64,
}

impl<'a> St<'a> {
    fn new(t: &'a Tables, apps: &'a [AppReq], v: Variant, asg: Vec<Binding>) -> St<'a> {
        let mut load: HashMap<(String, String), f64> = HashMap::new();
        let mut members: HashMap<(String, String), Vec<usize>> = HashMap::new();
        for (i, (a, b)) in apps.iter().zip(&asg).enumerate() {
            let r = Tables::resource(&a.home, b);
            *load.entry(r.clone()).or_insert(0.0) += occ_load(t, a, b);
            members.entry(r).or_default().push(i);
        }
        let pred: Vec<f64> = apps.iter().zip(&asg).map(|(a, b)| pred_one(t, a, b, load[&Tables::resource(&a.home, b)], v)).collect();
        let (mut ok, mut slack) = (0, 0.0);
        for (p, a) in pred.iter().zip(apps) {
            let c = contrib(*p, a.slo_ms);
            ok += c.0;
            slack += c.1;
        }
        St { t, apps, v, asg, load, members, pred, ok, slack }
    }

    /// score after moving function i to binding nb, without committing
    fn eval_move(&self, i: usize, nb: &Binding) -> (usize, f64, Vec<(usize, f64)>) {
        if residency_conflict(self.apps, &self.asg, i, nb) { return (0, f64::INFINITY, vec![]); }
        let a = &self.apps[i];
        let (ro, rn) = (Tables::resource(&a.home, &self.asg[i]), Tables::resource(&a.home, nb));
        let lo = self.load[&ro] - occ_load(self.t, a, &self.asg[i]);
        let ln = if ro == rn { lo + occ_load(self.t, a, nb) } else { self.load.get(&rn).cloned().unwrap_or(0.0) + occ_load(self.t, a, nb) };
        let mut newp: Vec<(usize, f64)> = vec![];
        let mut ok = self.ok as isize;
        let mut slack = self.slack;
        let mut visit = |j: usize, p: f64, ok: &mut isize, slack: &mut f64| {
            let (o0, s0) = contrib(self.pred[j], self.apps[j].slo_ms);
            let (o1, s1) = contrib(p, self.apps[j].slo_ms);
            *ok += o1 as isize - o0 as isize;
            *slack += s1 - s0;
            newp.push((j, p));
        };
        // moved function
        let p_i = pred_one(self.t, a, nb, ln, self.v);
        visit(i, p_i, &mut ok, &mut slack);
        for j in self.members.get(&ro).into_iter().flatten().filter(|j| **j != i) {
            let load = if ro == rn { ln } else { lo };
            let p = pred_one(self.t, &self.apps[*j], &self.asg[*j], load, self.v);
            visit(*j, p, &mut ok, &mut slack);
        }
        if ro != rn {
            for j in self.members.get(&rn).into_iter().flatten() {
                let p = pred_one(self.t, &self.apps[*j], &self.asg[*j], ln, self.v);
                visit(*j, p, &mut ok, &mut slack);
            }
        }
        (ok as usize, slack, newp)
    }

    fn commit(&mut self, i: usize, nb: Binding, ok: usize, slack: f64, newp: Vec<(usize, f64)>) {
        let a = &self.apps[i];
        let (ro, rn) = (Tables::resource(&a.home, &self.asg[i]), Tables::resource(&a.home, &nb));
        *self.load.get_mut(&ro).unwrap() -= occ_load(self.t, a, &self.asg[i]);
        *self.load.entry(rn.clone()).or_insert(0.0) += occ_load(self.t, a, &nb);
        if ro != rn {
            self.members.get_mut(&ro).unwrap().retain(|x| *x != i);
            self.members.entry(rn).or_default().push(i);
        }
        self.asg[i] = nb;
        for (j, p) in newp {
            self.pred[j] = p;
        }
        self.ok = ok;
        self.slack = slack;
    }
}

/// Coordinate descent over single-function bindings maximising predicted SLO satisfaction, then minimising normalised p99.
pub fn plan(t: &Tables, apps: &[AppReq], backends: &HashMap<String, Vec<String>>, v: Variant) -> Vec<Binding> {
    plan_ex(t, apps, backends, v, true)
}

/// `allow_remote = false` restricts every function to the engines of its own node (the planner without disaggregation).
pub fn plan_ex(t: &Tables, apps: &[AppReq], backends: &HashMap<String, Vec<String>>, v: Variant, allow_remote: bool) -> Vec<Binding> {
    let cands: Vec<Vec<Binding>> = apps
        .iter()
        .map(|a| t.candidates(&a.home, backends).into_iter().filter(|b| allow_remote || matches!(b, Binding::Local { .. })).collect())
        .collect();
    // starts: first local engine, best idle p99 per function, and two pseudo-random assignments
    let idle_best: Vec<Binding> = apps
        .iter()
        .zip(&cands)
        .map(|(a, cs)| cs.iter().min_by(|x, y| pred_one(t, a, x, 0.0, v).partial_cmp(&pred_one(t, a, y, 0.0, v)).unwrap()).unwrap().clone())
        .collect();
    let mut starts: Vec<Vec<Binding>> = vec![cands.iter().map(|c| c[0].clone()).collect(), idle_best];
    for k in 0..2u64 {
        let mut s = 0x9E3779B97F4A7C15u64.wrapping_mul(k + 1);
        starts.push(cands.iter().map(|c| { s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); c[((s >> 33) as usize) % c.len()].clone() }).collect());
    }
    let mut best: Option<(Vec<Binding>, (usize, f64))> = None;
    for start in starts {
        let start = fix_residency(apps, start, &cands);
        let mut st = St::new(t, apps, v, start);
        for _ in 0..6 {
            let mut improved = false;
            for i in 0..apps.len() {
                let mut bestmove: Option<(Binding, usize, f64, Vec<(usize, f64)>)> = None;
                for c in &cands[i] {
                    if *c == st.asg[i] { continue; }
                    let (ok, slack, np) = st.eval_move(i, c);
                    let cur = bestmove.as_ref().map(|b| (b.1, b.2)).unwrap_or((st.ok, st.slack));
                    if ok > cur.0 || (ok == cur.0 && slack < cur.1 - 1e-9) {
                        bestmove = Some((c.clone(), ok, slack, np));
                    }
                }
                if let Some((c, ok, slack, np)) = bestmove {
                    st.commit(i, c, ok, slack, np);
                    improved = true;
                }
            }
            if !improved { break; }
        }
        let sc = (st.ok, st.slack);
        if best.as_ref().map(|b| sc.0 > b.1 .0 || (sc.0 == b.1 .0 && sc.1 < b.1 .1)).unwrap_or(true) {
            best = Some((st.asg.clone(), sc));
        }
    }
    best.unwrap().0
}

// ---- baselines ----
pub fn plan_local_best(t: &Tables, apps: &[AppReq], backends: &HashMap<String, Vec<String>>) -> Vec<Binding> {
    apps.iter()
        .map(|a| {
            let b = backends[&a.home]
                .iter()
                .min_by(|x, y| {
                    let f = |b: &&String| t.prof.get(&(a.home.clone(), (*b).clone(), a.model.clone())).map(|e| e.p50_us).unwrap_or(f64::INFINITY);
                    f(x).partial_cmp(&f(y)).unwrap()
                })
                .unwrap();
            Binding::Local { backend: b.clone() }
        })
        .collect()
}

/// Always send inference to the node that owns the TPU (local when homed there).
pub fn plan_accel_all(apps: &[AppReq], accel_node: &str) -> Vec<Binding> {
    apps.iter()
        .map(|a| if a.home == accel_node { Binding::Local { backend: "tpu".into() } } else { Binding::Remote { peer: accel_node.into(), backend: "tpu".into() } })
        .collect()
}

/// Per-app fastest engine by idle service time, ignoring network and queueing.
pub fn plan_greedy_service(t: &Tables, apps: &[AppReq], backends: &HashMap<String, Vec<String>>) -> Vec<Binding> {
    apps.iter()
        .map(|a| {
            let cs = t.candidates(&a.home, backends);
            cs.into_iter()
                .min_by(|x, y| {
                    let f = |b: &Binding| {
                        let r = Tables::resource(&a.home, b);
                        t.prof.get(&(r.0, r.1, a.model.clone())).map(|e| e.svc_us).unwrap_or(f64::INFINITY)
                    };
                    f(x).partial_cmp(&f(y)).unwrap()
                })
                .unwrap()
        })
        .collect()
}

pub fn plan_random(t: &Tables, apps: &[AppReq], backends: &HashMap<String, Vec<String>>, seed: u64) -> Vec<Binding> {
    let mut s = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    apps.iter()
        .map(|a| {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let cs = t.candidates(&a.home, backends);
            cs[((s >> 33) as usize) % cs.len()].clone()
        })
        .collect()
}

/// Offload to the accelerator host only for models that fit its on-chip cache (<= 2048 units); otherwise the best local engine.
pub fn plan_accel_fit(apps: &[AppReq], accel_node: &str, t: &Tables) -> Vec<Binding> {
    apps.iter()
        .map(|a| {
            let w: u32 = a.model.trim_start_matches("mlp").parse().unwrap_or(0);
            if w > 2048 {
                return Binding::Local { backend: "r2q".into() };
            }
            if a.home == accel_node {
                Binding::Local { backend: "tpu".into() }
            } else if t.rtt.contains_key(&(a.home.clone(), accel_node.to_string())) {
                Binding::Remote { peer: accel_node.into(), backend: "tpu".into() }
            } else {
                Binding::Local { backend: "r2q".into() }
            }
        })
        .collect()
}

/// Lexicographic objective of a predicted assignment: (functions meeting their objective, normalised p99 sum).
pub fn objective(pred: &[f64], apps: &[AppReq]) -> (usize, f64) {
    let mut ok = 0;
    let mut slack = 0.0;
    for (p, a) in pred.iter().zip(apps) {
        let c = contrib(*p, a.slo_ms);
        ok += c.0;
        slack += c.1;
    }
    (ok, slack)
}

/// INFaaS/Clockwork-style baseline: functions are placed one by one (largest load first) on the reachable engine with the lowest
/// current utilisation among those whose idle p99 can meet the objective (else the lowest idle p99); no queueing model, no joint search.
pub fn plan_least_loaded(t: &Tables, apps: &[AppReq], backends: &HashMap<String, Vec<String>>) -> Vec<Binding> {
    let mut order: Vec<usize> = (0..apps.len()).collect();
    order.sort_by(|a, b| {
        let w = |i: usize| apps[i].rate_hz * t.prof.values().next().map(|_| 1.0).unwrap_or(1.0);
        w(*b).partial_cmp(&w(*a)).unwrap()
    });
    let mut load: HashMap<(String, String), f64> = HashMap::new();
    let mut out: Vec<Option<Binding>> = vec![None; apps.len()];
    for i in order {
        let a = &apps[i];
        let cands = t.candidates(&a.home, backends);
        let mut feas: Vec<(Binding, f64, f64)> = vec![]; // (binding, utilisation, idle p99)
        for c in cands {
            let r = Tables::resource(&a.home, &c);
            let Some(e) = t.prof.get(&(r.0.clone(), r.1.clone(), a.model.clone())) else { continue };
            let net = match &c { Binding::Remote { peer, .. } => t.rtt.get(&(a.home.clone(), peer.clone())).map(|x| x.1).unwrap_or(f64::INFINITY), _ => 0.0 };
            let idle = (e.p99_us + net) / 1e3;
            let u = (load.get(&r).cloned().unwrap_or(0.0) + a.rate_hz * e.occ_us * 1e-6) / t.servers(&r) as f64;
            feas.push((c, u, idle));
        }
        let ok: Vec<&(Binding, f64, f64)> = feas.iter().filter(|x| x.2 <= a.slo_ms && x.1 < 0.9).collect();
        let pick = if !ok.is_empty() { ok.into_iter().min_by(|x, y| x.1.partial_cmp(&y.1).unwrap()).unwrap().clone() } else { feas.iter().min_by(|x, y| x.2.partial_cmp(&y.2).unwrap()).unwrap().clone() };
        let r = Tables::resource(&a.home, &pick.0);
        let e = &t.prof[&(r.0.clone(), r.1.clone(), a.model.clone())];
        *load.entry(r).or_insert(0.0) += a.rate_hz * e.occ_us * 1e-6;
        out[i] = Some(pick.0);
    }
    out.into_iter().map(|b| b.unwrap()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(us: f64) -> Entry { Entry { occ_us: us, svc_us: us, p50_us: us, p99_us: us * 1.2 } }

    /// two functions with different models both prefer the FPGA of a fog host; the engine holds one model at a time,
    /// so the planner must give it to one of them only (with the same model, both may share it)
    #[test]
    fn fpga_holds_one_model() {
        let mut t = Tables::default();
        t.nodes = vec!["vf2".into(), "fog".into()];
        t.cores.insert("vf2".into(), 4);
        for m in ["mlp256", "mlp512"] {
            t.prof.insert(("vf2".into(), "r2q".into(), m.into()), e(20_000.0));
            t.prof.insert(("fog".into(), "fpga".into(), m.into()), e(1_500.0));
        }
        t.rtt.insert(("vf2".into(), "fog".into()), (3_000.0, 5_000.0));
        let mut be = HashMap::new();
        be.insert("vf2".to_string(), vec!["r2q".to_string()]);
        be.insert("fog".to_string(), vec!["fpga".to_string()]);
        let app = |id: &str, m: &str| AppReq { id: id.into(), home: "vf2".into(), model: m.into(), rate_hz: 5.0, slo_ms: 10.0 };
        let on_fpga = |asg: &[Binding]| asg.iter().filter(|b| matches!(b, Binding::Remote { backend, .. } if backend == "fpga")).count();

        let mixed = [app("a", "mlp256"), app("b", "mlp512")];
        assert_eq!(on_fpga(&plan(&t, &mixed, &be, Variant::Full)), 1);
        let same = [app("a", "mlp256"), app("b", "mlp256")];
        assert_eq!(on_fpga(&plan(&t, &same, &be, Variant::Full)), 2);
    }
}
