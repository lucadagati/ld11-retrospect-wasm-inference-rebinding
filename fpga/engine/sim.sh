#!/bin/bash
# RTL simulation in the usb104-litex container (on the server). Usage: mlp_ld11/sim.sh [model.r2q ...]
# 1) synthetic corner-case model; 2) LD11 models (default models/mlp64.r2q models/mlp256.r2q), 3 inferences each.
set -e
cd "$(dirname "$0")"
run() {  # prefix in0 nout
  sudo docker run --rm -u "$(id -u):$(id -g)" -v "$PWD:/w" -w /w usb104-litex bash -c \
    "cp $1.hex stim.hex && vvp -n tb.vvp +IN0=$2 +NOUT=$3 | tail -1"
  python3 check_sim.py $1
}
sudo docker run --rm -u "$(id -u):$(id -g)" -v "$PWD:/w" -w /w usb104-litex iverilog -g2012 -o tb.vvp tb.v eng.v
python3 make_stim.py stim_syn && run stim_syn 40 5
for m in ${@:-models/mlp64.r2q models/mlp256.r2q}; do
  b=stim_$(basename $m .r2q); python3 make_stim.py $b $m --only && run $b 64 16
done
