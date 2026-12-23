#!/bin/bash
# usage: redeploy.sh [rpi4|vf2|coral|fog ...]
# Run on the fog node (Mac mini). Pushes agent + worker to each board and restarts both
# (workers under a supervisor loop; state dirs are kept). Binaries come from the cross build on the
# compute server (cargo zigbuild, see README) copied into target/<triple>/release/ first.
#   rpi4  -> Pi 4 (SSH alias R2_SSH_RPI4, default raspi): agent + LiteRT worker on :7102
#   vf2   -> VisionFive 2 (R2_SSH_VF2, default visionfive2): agent + FPGA worker on :7103 (USB104 A7 on the VF2's
#            powered USB hub since 2026-12-23; bitstream: openFPGALoader -c digilent ~/fpga/mlp_ld11/build/top.bit)
#   coral -> Coral Dev Board Mini over USB networking (mendel@192.168.100.2, mdt key): agent + Edge TPU
#            worker on :7101, plus the TCP relay :7700 on this host (the fog hop)
#   fog   -> (FPGA on the Mac mini, superseded) FPGA worker on :7103 (serial port of the USB104 A7, FTDI latency timer 1 ms) and a fog
#            agent in Docker (linux/arm64) that only offers the `fpga` backend (--no-native), host port 7010
#            (7000 is taken by the macOS AirPlay receiver)
cd "$(dirname "$0")/.."
RPI4=${R2_SSH_RPI4:-raspi}; VF2=${R2_SSH_VF2:-visionfive2}
CORAL=${R2_SSH_CORAL:-mendel@192.168.100.2}
CORAL_OPT=(-o IdentitiesOnly=yes -i "${R2_CORAL_KEY:-$HOME/.config/mdt/keys/mdt.key}" -o ConnectTimeout=8)
FPGA_DIR=${R2_FPGA_DIR:-$(cd .. && pwd)/../FPGA-USB104A7/mlp_ld11}
A64=target/aarch64-unknown-linux-gnu/release/r2-agent
RV64=target/riscv64gc-unknown-linux-gnu/release/r2-agent
STOP='cd ~/r2 2>/dev/null || cd /home/mendel/cw; pkill -x r2-agent; for f in sup-*.pid worker-*.pid state/worker-*.pid; do [ -f $f ] && kill $(cat $f) 2>/dev/null; done; sleep 1'
for h in "$@"; do
  case $h in
  rpi4)
    scp -q $A64 $RPI4:~/r2/r2-agent.new && scp -q tools/worker.py $RPI4:~/r2/
    ssh $RPI4 "$STOP"'; cd ~/r2; mv r2-agent.new r2-agent; (setsid nohup sh -c "echo \$\$ > sup-7102.pid; while true; do ~/ld7/.venv/bin/python worker.py --engine tflite --models state/library --port 7102 --threads 1 >> worker.log 2>&1; sleep 1; done" > /dev/null 2>&1 < /dev/null &); (setsid nohup ./r2-agent serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json --board rpi4 --worker litert=127.0.0.1:7102 > agent.log 2>&1 < /dev/null &)' ;;
  vf2)
    scp -q $RV64 $VF2:~/r2/r2-agent.new
    scp -q -r ${R2_FPGA_DIR:-$(cd .. && pwd)/../FPGA-USB104A7/mlp_ld11}/{r2fpga.py,fpga_worker.py} $VF2:~/fpga/mlp_ld11/
    ssh $VF2 "$STOP"'; pkill -f "^python3 -I .*fpga_worker"; sleep 0.5; cd ~/r2; mv r2-agent.new r2-agent; (setsid nohup sh -c "echo \$\$ > sup-7103.pid; while true; do python3 -I ~/fpga/mlp_ld11/fpga_worker.py --dev /dev/serial/by-id/usb-Digilent_Digilent_Adept_USB_Device_210398AE9360-if01-port0 --models state/library --port 7103 >> fpga-worker.log 2>&1; sleep 1; done" > /dev/null 2>&1 < /dev/null &); (setsid nohup ./r2-agent serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json --board vf2 --worker fpga=127.0.0.1:7103 > agent.log 2>&1 < /dev/null &)' ;;
  coral)
    ssh "${CORAL_OPT[@]}" $CORAL "$STOP"
    scp -q "${CORAL_OPT[@]}" $A64 tools/worker.py $CORAL:/home/mendel/cw/
    ssh "${CORAL_OPT[@]}" $CORAL 'cd /home/mendel/cw; chmod +x r2-agent; (setsid nohup sh -c "echo \$\$ > sup-7101.pid; while true; do python3 worker.py --engine edgetpu --models state/library --port 7101 >> w_tpu.log 2>&1; sleep 1; done" > /dev/null 2>&1 < /dev/null &); (setsid nohup ./r2-agent serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json --board coral-mini --worker tpu=127.0.0.1:7101 > agent.log 2>&1 < /dev/null &); sleep 2; pgrep -x r2-agent >/dev/null && echo "coral: agent up"'
    scripts/partition.sh coral down; scripts/partition.sh coral up ;;
  fog)
    pkill -f "fpga_worker.py.*7103"; docker rm -f r2-fog >/dev/null 2>&1; sleep 1
    mkdir -p .run/fog/state/library; LIB=$PWD/.run/fog/state/library
    (cd "$FPGA_DIR"; nohup .venv/bin/python -I fpga_worker.py --models "$LIB" --port 7103 > /tmp/fpga-worker-7103.log 2>&1 < /dev/null &)
    docker run -d --name r2-fog --platform linux/arm64 -p ${R2_FOG_PORT:-7010}:7000 -v "$PWD/.run/fog:/r2" -v "$PWD/$A64:/r2-agent:ro" \
      -w /r2 debian:bookworm-slim /r2-agent serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json \
      --board fog-mac --no-native --worker fpga=host.docker.internal:7103 >/dev/null && echo "fog: agent container up" ;;
  *) echo "unknown target $h" >&2 ;;
  esac
done
