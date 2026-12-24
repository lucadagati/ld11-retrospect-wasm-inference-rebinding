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

**D5 (2026-12-24, after E5, before E5b): E5 outcome, lost row file, re-run, and a new accelerator family.**
- *E5 ran as registered* (22:28-00:07, seed 51, 60 scenarios, 4 policies). The pre-registered analysis was run once
  on the complete file (1200 rows). Its outputs, as recorded:
  - share of functions meeting the objective: ours 99.7 %, local 99.3 %, least-loaded 98.0 %, greedy 0.0 %;
  - H2: ours - least-loaded +1.7 pp (Holm p = 0.109, not supported); ours - greedy +99.7 pp (Holm p < 0.001);
  - H3: no function was bound to the FPGA by any policy (n = 0), so H3 could not be tested.
- *Design failure, found in that analysis.* `gen_accel` caps the rate at 400 Hz, and the cap bound all 1200
  functions. At 400 Hz the Pi and the VisionFive serve every function locally (the `local` policy meets 99.3 %),
  so the FPGA is never needed. Greedy picks LiteRT, the fastest engine at idle, whose single-process worker
  saturates at that rate (about 77 000 dropped requests). The cap predates the registration and was not checked
  against the measured capacities: an error of the design, not of the system. E5 is reported as run, with this
  explanation.
- *Lost rows.* At 00:35 a code sync from the Mac (`lxc push`, rsync without `--update`) overwrote
  `data/v3/place_accel.jsonl` with a 20-row partial copy taken at 22:35. The per-function rows of E5 are lost; the
  per-scenario log `.run/accel.log` survives. The same push replaced the controller inventory with an October copy,
  restored from `inventory.json.bak-20261223d` before any later run read it (E2 had loaded it at start). The sync
  tool now uses `--update` (never overwrites a newer file on the other side).
  - E5 is re-run unchanged (same seed, script and policies) to restore the data. The re-run is the published E5;
    any difference from the outputs above is reported.
  - *Re-run outcome* (00:42-04:07, 1200 rows, pre-registered analysis run once on the complete file): ours 98.3 %,
    least-loaded 98.7 %, local 98.7 %, greedy 0.0 %; H2: ours - least-loaded -0.3 pp (1 scenario won, 2 lost, Holm
    p = 0.564, not supported), ours - greedy +98.3 pp (Holm p < 0.001); H3: n = 0, not testable. `ours` and `local`
    chose the same binding for all 300 functions (the CPU kernel of the home board); greedy bound all to LiteRT on the
    Pi and dropped 123 454 requests. The differences from the first run (1-5 functions of 300 per policy) are within
    the run-to-run noise of a single function; the conclusions are unchanged.
- *E5b (new, confirmatory for H2b/H3b).* Family `accel2` (`gen_accel2` in `crates/r2-ctl/src/exp.rs`):
  - every function on the VisionFive: one or two CNN functions (cnn16/cnn32, which the FPGA cannot run) and two or
    three MLP functions (mlp128/256/512);
  - MLP rates 0.3/0.45/0.6 x the FPGA's open-loop capacity for that model; CNN rates set so that the joint CPU
    demand is 0.9, 1.1 or 1.3 x the VisionFive's cores; objectives 2-10 ms (MLP) and 10-100 ms (CNN), filtered at
    1.3 x the best idle p99 as in the other families;
  - 60 scenarios, seed 52, policies `ours,least-loaded,greedy,local`, output `data/v3/place_accel2.jsonl`,
    script `scripts/run_accel2.sh`, marker `.run/accel2.done`.
  - **H2b**: ours meets the objective for more functions than least-loaded and than greedy; two-sided Wilcoxon,
    Holm over the two, alpha 0.05.
  - **H3b**: |pred_p99 - p99| / p99 is smaller on `vf2:fpga` than on `coral:tpu` (functions under ours and
    least-loaded); one-sided Mann-Whitney, alpha 0.05. If either group has fewer than 10 functions, H3b is
    reported as not testable.
  - *Design check before the run*, on pilot seed 99, with `exp-place --dry 1` (plans only, nothing is run or
    analysed). Criterion: `ours` binds at least one function to the FPGA in at least a third of the scenarios. If it
    does not, only the load multipliers may change; the change is recorded here before seed 52 is run.
- *Design check of E5b (2026-12-24 00:45-00:55), pilot seed 99, 30 scenarios, plans only.* The criterion
  (`ours` binds a function to the FPGA in at least a third of the scenarios) failed three times:
  1. as registered above: `ours` used the FPGA in 0 of 30 scenarios (it moved the CNNs to the idle Pi);
     `local` was predicted to meet 7 % of the objectives, `least-loaded` used the FPGA in 6 scenarios;
  2. with the Pi carrying its own CNN load (0.8/1.0 x its cores; a structural change, recorded here): 0 of 30;
  3. with higher loads (VisionFive 1.2/1.5/1.8, Pi 1.0/1.2 x cores): 0 of 30, with `ours` predicted to meet 92 %
     of the objectives through the Pi's CPU and LiteRT.
  On this testbed the FPGA engine (UART, open-loop occupancy 1.5-2.0 ms, one resident model) is dominated for the
  planner: at idle the VisionFive's own CPU is faster, and under load other engines have more capacity. **E5b is
  therefore not run** and seed 52 is not used. H2b/H3b are withdrawn; the paper reports E5 (null for H2 against
  least-loaded, H3 not testable), the FPGA characterisation of E1, and this design check as the reason why the FPGA
  is not chosen. `gen_accel2` stays in the code with the last multipliers, for reproducibility of the check.

**D6 (2026-12-24, before any E8 network run): E8, device tier with an ESP32 (characterisation, no hypothesis).**
Added on Luca's request (plan of 2026-12-24). Hardware: ESP32-D0WD-V3 rev 3.1 (2 x Xtensa LX6, 240 MHz, 520 KB
SRAM, 4 MB flash), USB to the Mac mini, WiFi 2.4 GHz on the same access point as the boards.
- *Protocol.* New request `Call { app, req }` → `CallOut { checksum, service_us, nn_us }`: one invocation of the
  deployed function with its current binding. Device identities (Ed25519, `r2-ctl device-new`) travel in the signed
  peer list with `device: true`; an agent accepts only `Call` from them, and only the controller and devices may
  send `Call`. Firmware `device/esp32-client` (ESP-IDF 5.4.1, wolfSSL TLS 1.3 with Ed25519, agent certificate
  pinned by SHA-256 before any request, CBOR checked byte for byte against ciborium).
- *Already measured before this entry (engineering checks):*
  - wire format identical to ciborium;
  - functional test on a host agent (handshake 0.9 ms; a device that sends `Info` is refused; an unregistered
    device fails the handshake);
  - `esp32_audit.jsonl`: the C port of `r2q` is bit-exact on the ESP32 on the 4000 vectors of the FPGA audit (0
    mismatches on mlp64-512, weights in flash and, up to mlp256, in RAM).
- *E8a, call path.* Device → function, 1000 calls at 10 Hz per configuration, new TLS session per configuration:
  `rpi4` local r2q (mlp64, mlp512), `vf2` local fpga (mlp512), `rpi4` remote:vf2:fpga (mlp512) and
  remote:coral:tpu (mlp512); mlp64 on `rpi4` repeated with WiFi power save on (`ps=1`). Output
  `data/v3/e8_device.jsonl` (end-to-end time on the device, time in the agent, checksum, RSSI). Reported: median
  and p99 of the end-to-end time, and the difference from the agent's own call time in E1 (cost of the last WiFi hop).
- *E8b, rebinding on the device.* Model mlp512: local kernel (weights in flash, about 49 ms) against the same model
  on `rpi4` (local r2q); the device chooses per call, as in the controller (local if its sliding p99 over 50
  samples meets the objective, otherwise the binding with the lower p99), and runs the other binding every 20 calls
  on the same request (estimate refresh and output comparison). 1200 calls at 5 Hz in four equal phases:
  objective 100 ms, 20 ms, 20 ms with a real delay of 60 ms added by `tc netem` on the Pi towards the ESP32, and
  20 ms with the delay removed. Reported: share of calls within the objective per phase, number of calls between
  a phase change and the first call on the new binding, and the share of compared calls whose local and remote
  outputs agree (expected 100 %).
- E8 uses the boards only after E2-E4 and the E5 re-run are finished, and never during another campaign.

- **D7 (2026-12-24, before any analysis of E2 or E7).** The VisionFive 2 USB WiFi adapter (`wlx1884c16dfe29`) disappeared
  for about 10 s at 2026-12-24 00:20:20 CET (during E2, scenario ~40) and came back with the same address. The telemetry
  wrote malformed rows for that window: 2 in `data/wifi_v3_crowd4.jsonl`, 10 in `data/wifi_v3_accel.jsonl` (that E5 run
  is replaced anyway, D5). The E7 reader skips rows that are not valid JSON, and `wifi_probe.sh` now writes nulls when
  the adapter is missing. No E2 scenario is excluded: the outcome rule above already counts errors and drops as misses.

- **D8 (2026-12-24, before E3).** E3 runs after the E8 preparation, so its three slots use the agents and the controller
  of the E8 build. The inference and placement paths are unchanged: the agents only add the device `Call` request,
  and placement rows also carry `t_end_ms` for the E7 join. Slots: night 2026-12-24 (after the E5 re-run), morning
  2026-12-25 10:00, afternoon 2026-12-26 15:00, never overlapping E8 (`run_at.sh`, `.run/e8.running`).

**D9 (2026-12-24, 12:00, before the E3 morning/afternoon slots and before any E8 network data): E3 timing and E8 key.**
- *E3 slots.* On Luca's decision the two remaining E3 repetitions do not wait for their slots (D8: 25/12 10:00,
  26/12 15:00). They run back to back as soon as E8 frees the boards (`scripts/run_e3_now.sh`); the file names keep
  the slot names `morning` and `afternoon`, and the actual start times are in `.run/e3now.log`. The three
  repetitions therefore span night and afternoon of 24/12 rather than three times of day; the E3 analysis is
  unchanged and reports the actual times.
- *E8 device key.* The first E8 attempt (11:53) produced no rows: the controller writes Ed25519 keys as PKCS#8 v2
  (ring), which wolfSSL rejects (`R2DEV ERROR identity`). `scripts/e8_build.sh` now re-encodes the same 32-byte seed
  as PKCS#8 v1 (the derived public key equals the one in the device certificate), and the firmware prints the
  wolfSSL return codes on failure. A 20-call check against the Pi then passed (TLS 1.3, handshake 1.44 s). The empty
  output file of the failed attempt was removed; `run_e8.sh` now stops if its first run gives no rows and writes
  `.run/e8.done` only when E8b produced rows. No design parameter of E8 changed.

**D10 (2026-12-24, after the first E8b run, before its repetition): rebinding rule on the device.**
- The first E8b run (tag `e8b_rebind`, 1201 rows, kept in `data/v3/e8_device.jsonl`) stayed on the local kernel for
  all 1200 calls. With an objective of 20 ms in phases B-D the local kernel (about 50 ms) missed every call
  (phase B: 0 % met) while the remote function answered the periodic probes in about 12 ms. Cause: the firmware
  re-decided every call on sliding p99 estimates over the last 50 samples, and the remote estimate was refreshed only
  by the probe every 20 calls; with 50 samples the p99 is the maximum, so one remote outlier (123 ms) pinned the
  estimate for about 1000 calls. This is a design error of the firmware, not of the measured system.
- The firmware now follows the controller's rule (Section 3, Fig. seq-rebind): the binding is kept until two
  consecutive calls miss the objective; the other binding is then probed with 5 fresh calls, whose results replace its
  estimate, and chosen if it meets the objective or is faster; each decision is followed by a hold of 20 calls; a
  remote binding returns to the local kernel after two good periodic probes. Rows now carry `burst` and `switched`.
- E8b is repeated unchanged otherwise (same phases, rate, netem hook) with tag `e8b_rebind2`, after the two E3 slots
  (`E8_PART=b E8_AFTER=reps_afternoon.done`). The paper reports `e8b_rebind2` and states the outcome of the first
  version (macros `DevRebOld*`).

**Outcome note (2026-12-24, 14:40, after E3 and E8b).** Actual E3 start/end: night 01:30-05:13, `morning` 11:58-13:18,
`afternoon` 13:18-14:24 (all 24/12). E3 analysed as fixed (`analyze_v3.py`, table `generated/tab_reps_v3.tex`).
E8b repeated as `e8b_rebind2` (1201 rows, 14:25-14:29); the reaction macros `DevRebPh*React` (calls from the first
miss in a phase to the next switch) were added to the reporting after the run; they describe, not test.

**D11 (2026-12-24, 18:00, after E5 and before any profile or run with the new link): faster FPGA link and E9.**
- *Motivation.* E5 found the FPGA never chosen (H2 null against least-loaded, H3 not testable), and the E5b design
  check (D5) showed why: the UART link made the engine slower than the VisionFive's CPU and gave it less capacity
  than the other engines. On Luca's request we looked for ways around the link latency without rewiring the board.
  E5, its outcome and the E5b design check stay in the paper unchanged; E9 is reported next to them, not instead.
- *Link changes* (engineering, verified before this entry, no placement data involved):
  1. FTDI event character 0x00 (vendor request 0x06 through usbfs, no root): every inference response ends with two
     0x00 bytes of the cycle count, so the bridge sends the response at once instead of after the 1 ms latency timer;
     the host reads up to the first of the two and takes the second at the start of the next response
     (`r2fpga.Engine`, `evchar=True`).
  2. New bitstream `FPGA-USB104A7/mlp_ld11_6m` (same `eng.v`, PLL at 48 MHz, UART at 6 Mbaud, exact divider on both
     sides; Fmax 56.8 MHz after routing). Worker: `fpga_worker.py --baud 6000000 --mhz 48`.
  - Audit on the VisionFive (`~/fpga/mlp_ld11/audit_6m_20261224.txt`): 4000/4000 bit-exact (mlp64-512); host round
    trip p50/p99 315/346, 353/397, 455/490, 789/818 us (mlp64/128/256/512), against 997/1013, -, 997/1016, 1997/2020 us
    before (2 Mbaud, latency timer). Compute time +4 % (48 instead of 50 MHz).
- **E9 (confirmatory for H2c/H3c).**
  - Profiles: E1 repeated with the new link into `data/v4` (`OUT=data/v4 scripts/run_e1.sh`, then
    `scripts/run_e1_fill.sh` with the same `OUT` if VisionFive rows are missing, as in D4). The planner uses only
    these profiles.
  - Family `accel2` exactly as implemented after the D5 design check (`gen_accel2`, CNN + MLP on the VisionFive,
    the Pi with its own CNN load), no change to the generator.
  - *Design check* on pilot seed 99, 30 scenarios, `exp-place --dry 1`: criterion as in D5, `ours` binds at least
    one function to `vf2:fpga` in at least 10 of 30 scenarios. **If it fails, E9 is not run and the failure is
    reported; no parameter is tuned.**
  - Run: 60 scenarios, seed 53 (52 stays unused), policies `ours,least-loaded,greedy,local`, output
    `data/v4/place_accel2.jsonl`, script `scripts/run_e9.sh`, marker `.run/e9.done`, WiFi telemetry, `end1` down.
  - **H2c**: ours meets the objective for more functions than least-loaded and than greedy; two-sided Wilcoxon on
    the per-scenario share, Holm over the two, alpha 0.05.
  - **H3c**: |pred_p99 - p99| / p99 is smaller on `vf2:fpga` than on `coral:tpu` (functions under ours and
    least-loaded); one-sided Mann-Whitney, alpha 0.05; not testable if either group has fewer than 10 functions.
  - Also reported: functions bound to the FPGA per policy, and share meeting the objective per policy.
  - Analysis fixed in `scripts/analyze_v3.py` (section E9, macros `\vNine...`) before the run.
- *Outcome of the E9 design check (2026-12-24 18:27, seed 99, plans only, `data/v4/e9_design.jsonl`):* `ours` bound a
  function to `vf2:fpga` in **2 of 30** scenarios (criterion: 10). **E9 is not run**, seed 53 is not used, H2c/H3c are
  withdrawn, and nothing was tuned. With the new link the FPGA is faster than the VisionFive's CPU for one request at a
  time (through the agent, mlp512 p50 0.99 ms against 1.34 ms, `data/v4/fpga_agent.jsonl`), but its open-loop p99 is
  higher (2.13 ms against 1.64 ms, `data/v4/profile_open.jsonl`), because it serves one request at a time while the CPU
  has four cores; and the planner moves the CNNs to the Pi, which leaves enough CPU on the VisionFive for the MLPs
  (`ours`: 72 MLP functions on the CPU, 2 on the FPGA; `local` 19 and `least-loaded` 11 on the FPGA). The paper reports
  the faster link, this design check and its reason next to E5.

**D12 (2026-12-24, 22:00, after all analyses; record of items not reported as registered, written during the internal review).**
- *E2 incident.* The Wi-Fi outage of D7 aborted the deployment of scenario 42 (`least-loaded`, health check failed);
  the controller re-ran it once with the same seed and index, as the exclusion rule requires, and it succeeded. The
  paper reports H1 also without scenarios 35-45 as a sensitivity check (`analyze_review.py`, section 14).
- *E3 dropped run.* In the `morning` slot of `cnn-stress`, the `ours` run of scenario 2 failed its deployment health
  check twice (`.run/rep_morning_cnn-stress.log`) and was dropped as registered. The paper reports the family also with
  that scenario removed from every run. E3 was registered without hypothesis tests; the Wilcoxon/Holm tests the paper
  reports on E3 are labelled exploratory.
- *E6* (native Edge TPU worker in C) was not run; the paper does not report it.
- *E7* is reported as a Spearman correlation of the home board's signal with `p99_met` in the E2 sample; the registered
  regression on signal and retries was not run.

**D13 (2026-12-24, 23:00, after all analyses; numerical fix in the registered tests).** The per-scenario differences
passed to the Wilcoxon test are differences of fractions; floating-point noise broke exact ties, so scipy ranked them as
distinct and applied no tie correction. All analysis scripts now round the differences to 9 decimals before the test.
H1 becomes one-sided p = 0.00094 instead of 0.00044 (still below the registered alpha = 0.025, and below 0.001 after
Holm); no significance decision in the paper changes.
