# RETROSPECT: run-time rebinding of the engine behind WASI-NN calls

Reference implementation, FPGA engine, measurement scripts, raw data and paper sources for

> L. D'Agati, G. Tricomi, F. O. Mirto, G. Merlino. *Where Should Edge WebAssembly Inference Run? Engine Rebinding on Heterogeneous IoT Boards.* Under review.

The same content is published at [github.com/ProSoDiAC/LD11-retrospect-wasm-inference-rebinding](https://github.com/ProSoDiAC/LD11-retrospect-wasm-inference-rebinding), the URL cited in the paper, and at [github.com/lucadagati/ld11-retrospect-wasm-inference-rebinding](https://github.com/lucadagati/ld11-retrospect-wasm-inference-rebinding).

RETROSPECT (secuRE inTegration middlewaRe fOr cpS comPutE ConTinuum) keeps a WebAssembly inference function next to its sensor. An orchestrator then decides at run time which engine serves the function's WASI-NN calls:
- a built-in INT8 kernel, a LiteRT worker, an Edge TPU worker or an FPGA engine;
- on the same node or on a peer.

The repository holds everything needed to rebuild the project: the runtime (agent, controller and planner, Kubernetes operator, guest functions), the model builders, the FPGA engine with its open-source build flow, the scripts that produced every number of the paper, the raw results, the LaTeX sources of the paper and the earlier microcontroller prototype.

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the architecture, the enrolment and rollout sequence, the call path with run-time rebinding, the control workflow and the experiment pipeline.

## Layout

| Path | Content |
|---|---|
| `crates/r2-core` | built-in INT8 engine (bit-exact with TFLite fixed-point arithmetic; MLP and convolution), wire format, identity, pinned mutual TLS 1.3, protocol |
| `crates/r2-agent` | agent: Wasmtime host with a rebindable WASI-NN interface, remote peer backend, signed atomic deployment, load runner |
| `crates/r2-ctl` | controller: enrolment, signing, placement (`placement.rs`) and the experiment drivers (`exp.rs`) |
| `crates/r2-operator` | Kubernetes operator (`Application` and `Device` custom resources) |
| `guests/` | Wasm functions (`g-nn`: offload through WASI-NN; `g-native`: kernel inside the sandbox); prebuilt modules in `guests/wasm` |
| `models/` | builders for the MLP and CNN families and the bit-exactness checks; `models/out` holds the generated models (TFLite, Edge TPU, native `.r2q`) and test vectors |
| `tools/` | accelerator worker (Edge TPU / LiteRT, with watchdog) and the fog TCP relay |
| `baselines/` | container and plain-process cold-start baselines |
| `scripts/` | deployment to the boards, campaign drivers, crash and attack tests, `analyze.py` and `make_tables.py` (raw data to tables, figures and macros) |
| `data/` | raw results of all experiments (JSON lines) |
| `k8s/` | custom resource definitions and a demo manifest |
| `fpga/` | INT8 engine for an Artix-7 FPGA (Digilent USB104 A7): Verilog, simulation, host client, worker, audit; open-source build flow |
| `paper/` | LaTeX sources of the paper (`main.tex`, `sections/`, generated tables and macros, figures) |
| `legacy/retrospect-v1/` | the first RETROSPECT prototype (Kubernetes CRDs, gateway, Zephyr + WAMR firmware on Renode-emulated microcontrollers), AGPL-3.0 |

## Build and test

```
cargo build --release
cargo test --release -p r2-core -p r2-ctl
cargo zigbuild --release -p r2-agent --target aarch64-unknown-linux-gnu.2.28   # Pi 4, Coral (glibc 2.28), fog container
CARGO_TARGET_RISCV64GC_UNKNOWN_LINUX_GNU_LINKER=riscv64-linux-gnu-gcc CC_riscv64gc_unknown_linux_gnu=riscv64-linux-gnu-gcc \
  cargo build --release -p r2-agent --target riscv64gc-unknown-linux-gnu        # VisionFive 2 (Ubuntu gcc-riscv64-linux-gnu)
```

zig 0.12/0.13 fail on the riscv64 glibc startup code, hence the GNU cross toolchain for the VisionFive 2.

### Testbed scripts

Run on the fog host (the machine that holds the Coral relay and the FPGA, and reaches the boards over SSH):

- `scripts/redeploy.sh rpi4 vf2 coral fog` pushes and restarts agents and workers; `fog` starts the FPGA worker and a
  fog agent in Docker that serves only the `fpga` backend (`r2-agent serve --no-native`).
- `scripts/netem.sh <host> apply|clear|show` applies a real `tc netem` impairment to the traffic towards given peers;
  `scripts/impair_real.sh` maps the controller's impairment onto it when `R2_NETEM` is set (see `ctl.rs`).
- `scripts/partition.sh <peer> down|up` cuts a peer for the failover experiment when `R2_PARTITION` is set.
- `scripts/wifi_probe.sh <tag> <interval> <hosts...>` records signal, bitrate and counters to `data/wifi_<tag>.jsonl`.

`PREREG.md` fixes hypotheses, families, seeds and tests of the follow-up campaigns before they are run.

The generated models are in `models/out`. To regenerate them you need TensorFlow and the Edge TPU compiler:

```
python models/make_models.py   # MLP family
python models/make_cnn.py      # CNN family
python models/verify_r2q.py 64 128 256 512 1024 2048 4096; python models/verify_cnn.py 8 16 32 64 128
```

## Reproducing the analysis and the paper

- `scripts/analyze.py`, `scripts/make_tables.py` and `scripts/operator_table.py` regenerate every table, figure and macro of the paper from `data/*.jsonl`. They write into `paper/` by default; `PAPER_DIR` overrides the output directory.
- `fpga/engine/paper_artifacts.py` writes the macros of the FPGA section.
- The paper then builds with `latexmk -pdf main.tex` in `paper/`.

Re-running the experiments requires the boards:
- a Raspberry Pi 4, a VisionFive 2 and a Coral Dev Board Mini behind a fog relay;
- for the FPGA engine, a Digilent USB104 A7 on a host.

The board addresses, the controller state and the enrolment tokens are specific to a deployment and are not part of the repository. `scripts/redeploy.sh` shows how agents and workers are started.

## FPGA engine

`fpga/engine` contains an INT8 engine for the Artix-7 XC7A100T:
- 16 multiply-accumulate lanes and up to 320 KB of weights in block RAM;
- the per-channel fixed-point requantisation of TFLite, which is the arithmetic of the built-in kernel;
- a 2 Mbaud serial link.

It runs the MLP family up to width 512. Over 4000 test inputs its outputs equal those of the built-in kernel in every case.

- **Build:** on a Linux host with Docker, `cd fpga && SYNTH_EXTRA=-nodsp ./build.sh engine eng.v top.v`. This uses the openXC7 toolchain (Yosys + nextpnr-xilinx; `fpga/toolchain/Dockerfile` adds LiteX). A prebuilt bitstream is in `fpga/engine/build/top.bit`.
- **Program:** `openFPGALoader -c digilent fpga/engine/build/top.bit`.
- **Serve:** `python3 fpga/engine/fpga_worker.py --models models/out --port 7103`. The worker speaks the same protocol as `tools/worker.py`, so the agent uses it as `--worker fpga=<host>:7103`. On macOS, install `pyusb` (with libusb). The worker then sets the FTDI latency timer to 1 ms, which brings a call from about 16 ms down to about 1 ms; Linux does this through sysfs.

Details are in [fpga/engine/README.md](fpga/engine/README.md).

## License

- Apache License 2.0 for everything except `legacy/retrospect-v1`, which keeps its own AGPL-3.0 license (see `legacy/retrospect-v1/LICENSE`).
- The Zephyr SDK, the Zephyr workspace and WAMR used by the legacy firmware are third-party projects and are not included. See `legacy/retrospect-v1/README.md` for how to obtain them.

A continuous-integration workflow (build, unit tests, regeneration of the tables) is provided as `docs/ci.yml.example`. Copy it to `.github/workflows/ci.yml` to enable it.

## Citation

See [CITATION.cff](CITATION.cff).
