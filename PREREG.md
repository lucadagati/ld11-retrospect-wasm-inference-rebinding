# Pre-registration of the 2026-12/2027-01 hardware campaigns

Written and committed on 2026-12-23, **before** any of the runs below. Hypotheses, families, scenario counts,
seeds, tests and thresholds are fixed here; any later change goes into "Deviations" with its date and reason,
and the paper reports it.

## Testbed for these campaigns

| Tier | Node | Role |
|---|---|---|
| Cloud | compute server (controller `r2-ctl`, kind cluster for the operator) | planning, signing, measurement driver |
| Fog | Mac mini: TCP relay to the Coral board (:7700) (until D1 also the FPGA, see Deviations) | network hop, never a home |
| Edge | Raspberry Pi 4 (aarch64, LiteRT + built-in kernel), VisionFive 2 (riscv64, built-in kernel + USB104 A7 FPGA after D1), Coral Dev Board Mini (Edge TPU + built-in kernel) | homes of the functions, engines |

All boards on the same WiFi segment. The VisionFive's cable (`end1`) is down during every run. WiFi telemetry
(`scripts/wifi_probe.sh <tag> 2 raspi visionfive2`) runs for the whole duration of every campaign. Before each
campaign: `profile-all` with the fog node enrolled, then `profile-open` and `rtt` (E1); the planner uses only
those profiles.

## Outcome and tests (common to E2, E3, E5)

- Unit of analysis: the scenario. Outcome: share of the scenario's functions whose measured p99 meets the
  objective (`p99_met`, run of 12 s after 3 s warm-up, concurrency 4, as in the published campaigns).
- Paired comparison planner (`ours`) minus baseline, per scenario. Test: Wilcoxon signed-rank (zero differences
  dropped, scipy default), Holm correction across the baselines listed for each hypothesis.

## Hypotheses

**H1 (E2, confirmatory, crowd family).** On the four-tier testbed, the planner meets the objective for more
functions than the load-aware heuristic (`least-loaded`) in the crowd family.
- 80 scenarios, seed 41, policies `ours,least-loaded,local`, output `data/place_crowd4.jsonl`.
- Sample size from the three earlier samples (86 scenarios): mean paired difference +6.4 pp, SD 20.3 pp;
  bootstrap power of a one-sided Wilcoxon at alpha 0.025 is 0.86 with 80 scenarios.
- Primary test: one-sided (greater) Wilcoxon, ours vs least-loaded, alpha 0.025. Secondary: ours vs local
  (Holm over the two). The result is reported in either direction; a null result replaces the claim in the paper.
- Crowd models (mlp1024+, cnn) do not fit the FPGA, so the fog node is not a candidate in this family: H1 tests
  the same claim as before on a rebooted testbed with new seeds.

**H2 (E5, accelerator mix).** In the new `accel` family (`gen_accel` in `crates/r2-ctl/src/exp.rs`: five
functions on the Pi or the VisionFive, models mlp128/256/512, rates 0.6/0.9/1.2 x local capacity, objectives
2-50 ms), the planner, which models the one-model-at-a-time residency of the FPGA, meets the objective for more
functions than `least-loaded` and than `greedy` (fastest idle engine).
- 60 scenarios, seed 51, policies `ours,least-loaded,greedy,local`, output `data/place_accel.jsonl`.
- Test: two-sided Wilcoxon, Holm over {least-loaded, greedy}, alpha 0.05. No prior effect size exists for this
  family, so the power is unknown; the sample size is fixed by the time budget, not by peeking.

**H3 (E5, predictability).** The prediction error of the p99 is smaller for functions bound to the FPGA than
for functions bound to the remote TPU.
- Data: all functions of H2 under `ours` and `least-loaded` with resource `fog:fpga` or `coral:tpu`.
- Metric: |pred_p99 - p99| / p99 per function. Test: one-sided Mann-Whitney U, alpha 0.05.

**H4 (E4, real versus emulated impairment, estimation).** We re-run the crossover (VisionFive to Pi LiteRT and
to the Coral TPU, mlp2048) and the failover experiment (`--kind impair`, the three policies) with the delay
applied by `scripts/netem.sh` on the home board (destination-filtered, same delay/jitter/loss values as the
published emulated runs) instead of the agent. We report, without a significance test:
- the break-even delay under real and emulated impairment, with bootstrap 95 % intervals;
- the p99 during the fault window under real and emulated impairment.
Expectation: break-even within the intervals of each other. Loss is real here (TCP retransmissions), so we
expect a heavier p99 tail than the emulated stall at equal loss rate.

## E3: repetitions (precision, no hypothesis)

The first 10 scenarios of `mixed`, `stress`, `cnn-mixed`, `cnn-stress` (seeds as in the published campaigns),
three repetitions each, in three time slots (morning, afternoon, night) on different days, policies
`ours,least-loaded,local,greedy`. Reported: mean and SD of the share per policy, and the fraction of per-function
outcomes that agree across repetitions.

## E6: native Edge TPU worker (engineering comparison)

C worker on libedgetpu on the Coral, same protocol as `tools/worker.py`. Same models as the published TPU
profiles, `profile` with n = 1000 for each worker, alternating the two workers in blocks of 1000 calls, three
blocks each. Reported: median and p99 per worker and the difference of medians with a bootstrap interval.

## E7: WiFi as a covariate (exploratory)

Regression of per-function prediction error and `p99_met` on signal and retries of the home board, joined by
timestamp from `data/wifi_*.jsonl`. Exploratory only, and labelled as such.

## Exclusions and stopping

- A scenario is excluded only if an agent or a worker becomes unreachable during it (logged by the controller).
  The scenario is then re-run once with the same seed and index (`--start`); if it fails again it is dropped
  and reported.
- No interim analysis of H1 or H2: the analysis scripts are not run on partial files of these campaigns.
- Board contention (Pi shared with LD1, FPGA shared with other sessions) only delays a campaign; it never
  shortens one.

## Deviations

**D1 (2026-12-23, before any run of this plan): the FPGA moved from the fog host to the VisionFive 2.**
The USB104 A7 now hangs off a powered USB hub on the VisionFive 2, whose agent serves it as a local engine
(`--worker fpga=127.0.0.1:7103`, FTDI latency timer 1 ms via ASYNC_LOW_LATENCY). The fog agent in Docker is
retired and removed from the inventory; the Mac mini remains the fog hop to the Coral board only. Reason:
an edge accelerator reachable without relay, no Docker hop (about 1 ms), and a cleaner cloud/fog/edge split.
Consequences:
- Testbed table: Fog = Mac mini (Coral relay); Edge = Pi 4, VisionFive 2 + FPGA, Coral board.
- H2 and H3 are unchanged in design, seeds and tests. The FPGA is now local for functions homed on the
  VisionFive and remote (over WiFi, peer-to-peer) for those homed on the Pi; H3 compares `vf2:fpga` with
  `coral:tpu` as before.
- Measured before the runs (engine characterisation, not outcomes of H1-H4): bit-exact 4000/4000 on
  mlp64-512 from the VisionFive; call latency through the agent p50 0.95/1.62/1.69 ms for mlp64/256/512, versus
  0.05/0.38/1.30 ms for the VisionFive's own kernel at idle; from the Pi over WiFi p50 2.9 ms, p99 6.1 ms
  (mlp256). The FPGA therefore helps only as extra capacity under contention or for its predictability, which is
  what H2 and H3 test.

**D2 (2026-12-23, before any run): operational details fixed before the runs.**
- All new data go to `data/v3/` (published files in `data/` are left untouched); the planner of E2-E5 uses the E1
  profiles and probes (`data/v3/profile.jsonl`, `profile_open.jsonl`, `rtt.jsonl`).
- Scripts: `scripts/run_e1.sh` (E1), `run_accel.sh` (E5), `run_crowd4.sh` (E2), `run_netem.sh` (E4), `run_reps2.sh
  <slot>` (E3), each with WiFi telemetry in `data/wifi_v3_*.jsonl`.
- E4 re-runs the agent-emulated configuration right before the real one (`crossover_emulated` / `crossover_real`,
  `failover_emulated` / `failover_real`), so that H4 compares the two under the same conditions rather than against
  the October runs. The October runs are reported alongside as a third reference.

**D3 (2026-12-23, before any run): analysis code and one change to H4.**
- The analysis of H1-H4 and E3 is fixed in `scripts/analyze_v3.py` (macros `\v...` in `paper/generated/v3.tex`).
  It analyses a campaign only after its `.run/<name>.done` marker exists. It was tested on copies of the October
  files (crowd3 gives +5.8 pp, as published) and on nothing from `data/v3`.
- H4: the crossover driver stores only the p50/p99 of each (home, engine, width, delay) point, not the calls,
  so bootstrap intervals of the break-even delay cannot be computed. H4 is reported instead as (a) the number of
  configurations whose break-even delay is the same under real and emulated impairment, (b) the median and range
  of the per-point difference of the p50 (real minus emulated), and (c) attainment and median per-second p99 in
  the fault window of the failover runs.

**D4 (2026-12-23, after E1, before E2-E5): E1 completed for the VisionFive 2; one correction to D1.**
- With `end1` down, the controller reaches the boards through a Tailscale relay (DERP, about 90 ms; the boards talk
  to each other directly on the LAN). In `profile-all`, 23 calls *from* the VisionFive failed to open their control
  connection within 5 s ("connection timed out"): its local `r2q` rows for mlp512-4096 and the five CNNs, its `fpga`
  rows (mlp64-512) and `remote:rpi4:r2q` for mlp64/128. No measurement was involved: the connection never opened.
- Fix: `Ctl::connect` now retries the connection up to four times (timeout 10 s, back-off 1-8 s). Nothing has
  been sent before the connection opens, so the retry cannot repeat a request.
- The retry was not enough: the VisionFive's relayed link dropped its DERP connection 11 times in 90 minutes
  (the Pi's and the Mac mini's Tailscale paths are direct and had none), and 3 rows failed again. The controller
  now reaches the VisionFive agent through the fog host, which shares the LAN with the boards
  (`scripts/vf2_tunnel.sh`: ssh forward 127.0.0.1:17000 → 192.168.0.149:7000 via the Mac mini; inventory address
  changed, backup `inventory.json.bak-20261223d`; ssh to the VisionFive likewise via ProxyJump). This is the same
  pattern already used for the Coral board. Only controller-agent RPCs take this path; the requests between boards,
  which are what the experiments measure, are unchanged. TLS still pins the agent certificate end to end.
- `scripts/run_e1_fill.sh` re-measures exactly those 23 rows with the same request (`scripts/profile_fill.py`,
  same fields, appended to `data/v3/profile.jsonl`; the file before the fill is kept as `profile.jsonl.pre_fill`).
  It then runs `profile-open` on the VisionFive alone and appends the open-loop rows that were missing
  (`profile_open.jsonl.pre_fill` kept).
- The other errors in the E1 log are expected and also absent in October: the Coral board cannot reach the LAN
  (no `coral remote:*` rows), and the FPGA engine rejects CNNs and MLPs wider than 512.
- Correction to D1: the "from the Pi over WiFi p50 2.9 ms" figure was taken while the VisionFive still had its cable
  up. With both boards on WiFi (the campaign set-up), E1 gives p50 4.8-5.4 ms and p99 10-15 ms for
  `rpi4 → remote:vf2:fpga` on mlp64-512 (`profile.jsonl`, `fpga_agent.jsonl`).
