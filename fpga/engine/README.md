# LD11 FPGA engine (`mlp_ld11/`)

INT8 MLP engine for the USB104 A7 (XC7A100T) used as the "fpga" engine behind WASI-NN in LD11 (RETROSPECT).
Self-contained: it depends only on the LD11 model format (R2Q1) and on its integer semantics
(`LD11/r2/crates/r2-core/src/r2q.rs`: TFLite fixed-point requantisation, per-channel mult/shift, fused ReLU).

## Engine (`eng.v`, `top.v`, `eng.xdc`)
- 16 MAC lanes, weights in BRAM (20 480 B per lane = 320 KB), 2048 output channels (bias/mult/shift), activation
  buffers of 1024, up to 4 fully connected layers. 50 MHz from the PLL, no DSP slices (`-nodsp`).
- Requantisation in its own unit (32x32 multiply 8 bits per cycle, ~13 cycles per channel), overlapped with the MACs of
  the next 16 channels through shadow accumulators.
- UART 2 Mbaud (DIV = 25 at 50 MHz). Protocol in the header of `eng.v` (`P`, `W`, `B`, `M`, `S`, `C`, `I`).
- Fits: mlp64, mlp128, mlp256, mlp512 (mlp512 uses 18 944 of 20 480 B per lane). Not: mlp1024 and larger, CNN (R2Q2).
- Build (server): `lxc push FPGA-USB104A7 && lxc run FPGA-USB104A7 syn11 -- env SYNTH_EXTRA=-nodsp ./build.sh mlp_ld11 top.v eng.v`
  → 7825 LUT (6%), 80 RAMB36 + 11 RAMB18, 0 DSP, Fmax 54.2 MHz after routing (runs at 50 MHz).
- RTL simulation (server): `bash mlp_ld11/sim.sh` (synthetic corner-case model + mlp64 + mlp256, compared with the
  Python reference).

## Host side (pure Python, no dependencies)
- `r2fpga.py`: R2Q1 reader, bit-exact reference (port of r2q.rs), packer, UART client (`Engine`).
- `make_vectors.py N models...` (server): checks the reference against the LD11 TFLite vectors (`*.vec.json`), writes
  `vec/<model>_in.bin` / `_exp.bin`.
- `audit.py models...` (Mac mini): load time, exactness, cycles, host round trip → `audit_results.txt`.
- `fpga_worker.py --models models [--port 7103] [--preload mlp256] [--bind 0.0.0.0]`: TCP worker wire-compatible with
  `r2/tools/worker.py` (r2-agent `worker:<host:port>`). `service_us` = engine compute time (cycles / 50 MHz).
  A request with an empty name returns `"<loaded model> <last load time in us>"`.

## Results (2026-12-23, `audit_20261223.txt`)
| model | exact | engine time | weight load (UART) |
|---|---|---|---|
| mlp64 | 1000/1000 | 45.2 µs (2260 cycles) | 0.24 s |
| mlp128 | 1000/1000 | 84.1 µs (4204 cycles) | 0.33 s |
| mlp256 | 1000/1000 | 172.6 µs (8632 cycles) | 0.64 s |
| mlp512 | 1000/1000 | 498.4 µs (24 920 cycles) | 1.75 s |

The engine time is constant (same cycle count for every input). Seen from the Mac mini one request takes ~16 ms
(p50 15.98 ms, p99 16.2 ms): this is the latency timer of the FTDI USB-serial bridge on macOS, not the engine.
On Linux the latency timer can be set to 1 ms (`r2fpga.Engine` does it via sysfs), which would bring the round trip to
about 1–2 ms. We keep the board on the Mac mini and report the engine time from the cycle counter.
