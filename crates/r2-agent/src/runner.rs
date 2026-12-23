//! Open-loop request generator + worker pool executing a deployed Wasm function. Latency = arrival -> completion.
use crate::wasmhost::{App, Runtime};
use anyhow::{anyhow, Result};
use r2_core::proto::{LiveStats, RunResult, RunSpec};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub struct Live {
    pub completed: AtomicU64,
    pub errors: AtomicU64,
    ring: Mutex<VecDeque<u32>>,
}

impl Live {
    pub fn new() -> Arc<Live> {
        Arc::new(Live { completed: AtomicU64::new(0), errors: AtomicU64::new(0), ring: Mutex::new(VecDeque::new()) })
    }
    fn push(&self, us: u32) {
        let mut r = self.ring.lock().unwrap();
        if r.len() >= 512 {
            r.pop_front();
        }
        r.push_back(us);
    }
    /// forget the latency window (called on rebinding so that the controller judges the new binding on its own samples)
    pub fn clear(&self) {
        self.ring.lock().unwrap().clear();
    }
    pub fn snapshot(&self) -> LiveStats {
        let mut v: Vec<u32> = self.ring.lock().unwrap().iter().cloned().collect();
        v.sort_unstable();
        let q = |p: f64| if v.is_empty() { 0 } else { v[((v.len() - 1) as f64 * p).round() as usize] };
        LiveStats { completed: self.completed.load(Ordering::Relaxed), errors: self.errors.load(Ordering::Relaxed), p50_us: q(0.5), p99_us: q(0.99), window: v.len() as u32, binding: None, seq: 0 }
    }
}

pub fn proc_cpu_ms() -> u64 {
    let s = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let after = s.rsplit(')').next().unwrap_or("");
    let f: Vec<&str> = after.split_whitespace().collect();
    // fields after the comm: state is f[0]; utime = f[11], stime = f[12] (clock ticks)
    let tick = |i: usize| f.get(i).and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
    (tick(11) + tick(12)) * 10
}

pub fn proc_rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status").unwrap_or_default().lines().find(|l| l.starts_with("VmHWM:")).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse().ok()).unwrap_or(0)
}

pub struct Job {
    pub handle: Option<JoinHandle<RunResult>>,
    pub live: Arc<Live>,
    pub stop: Arc<AtomicBool>,
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) as f64 + 1.0) / ((1u64 << 53) as f64 + 1.0)
    }
}

pub fn start(rt: Arc<Runtime>, app: Arc<App>, spec: RunSpec, live: Arc<Live>) -> Result<Job> {
    let stop = Arc::new(AtomicBool::new(false));
    let (stop2, live2) = (stop.clone(), live.clone());
    let (tx, rx) = channel::<(u32, Instant)>();
    let rx = Arc::new(Mutex::new(rx));
    let t0 = Instant::now();
    let cpu0 = proc_cpu_ms();
    let results: Arc<Mutex<RunResult>> = Arc::new(Mutex::new(RunResult::default()));
    let mut workers = vec![];
    for _ in 0..spec.concurrency.max(1) {
        let (rt, app, rx, results, live, spec2) = (rt.clone(), app.clone(), rx.clone(), results.clone(), live.clone(), spec.clone());
        workers.push(std::thread::spawn(move || -> Result<()> {
            let mut sess = app.session(&rt).map_err(|e| anyhow!("{e}"))?;
            loop {
                let item = rx.lock().unwrap().recv_timeout(Duration::from_millis(200));
                let (req, sched) = match item {
                    Ok(x) => x,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                };
                if Instant::now().duration_since(sched) > Duration::from_secs(3) {
                    results.lock().unwrap().dropped += 1;
                    continue;
                }
                if spec2.fresh {
                    sess = app.session(&rt).map_err(|e| anyhow!("{e}"))?;
                }
                let r = sess.handle(req);
                let done = Instant::now();
                let soj = done.duration_since(sched).as_micros().min(u32::MAX as u128) as u32;
                let rel_ms = done.duration_since(t0).as_millis() as u32;
                let measured = sched.duration_since(t0).as_secs_f64() >= spec2.warmup_s;
                let mut res = results.lock().unwrap();
                match r {
                    Ok((c, t, _)) if c != 0 => {
                        live.completed.fetch_add(1, Ordering::Relaxed);
                        live.push(soj);
                        if measured {
                            res.sojourn_us.push(soj);
                            res.nn_us.push((t.nn_ns / 1000) as u32);
                            res.service_us.push(t.service_us as u32);
                            res.t_ms.push(rel_ms);
                            res.checksum_xor ^= c as u64;
                        }
                    }
                    _ => {
                        live.errors.fetch_add(1, Ordering::Relaxed);
                        if measured {
                            res.errors += 1;
                            res.err_t_ms.push(rel_ms);
                        }
                    }
                }
            }
        }));
    }
    let results2 = results.clone();
    let spec2 = spec.clone();
    let handle = std::thread::spawn(move || {
        let mut rng = Rng(spec2.seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
        let end = Duration::from_secs_f64(spec2.duration_s + spec2.warmup_s);
        let mut next = Duration::ZERO;
        let mut issued = 0u64;
        while next < end && !stop2.load(Ordering::Relaxed) {
            let target = t0 + next;
            loop {
                let now = Instant::now();
                if now >= target {
                    break;
                }
                let d = target - now;
                // pure sleep: a spinning dispatcher per application would steal a core from the functions it drives
                std::thread::sleep(d);
            }
            let _ = tx.send((issued as u32, target));
            issued += 1;
            let gap = if spec2.rate_hz > 0.0 { -rng.next().ln() / spec2.rate_hz } else { 1.0 };
            next += Duration::from_secs_f64(gap);
        }
        drop(tx);
        for w in workers {
            let _ = w.join();
        }
        let mut r = std::mem::take(&mut *results2.lock().unwrap());
        r.issued = issued;
        r.agent_cpu_ms = proc_cpu_ms().saturating_sub(cpu0);
        r.agent_rss_kb = proc_rss_kb();
        r
    });
    Ok(Job { handle: Some(handle), live: live2, stop })
}
