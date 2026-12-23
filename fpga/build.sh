#!/bin/bash
# Usage (on a Linux host with Docker): ./build.sh <design_dir> <top.v...>   -> <design_dir>/build/top.bit
# Open-source openXC7 toolchain in Docker (regymm/openxc7). The chip database is built once and cached in ./chipdb.
# For arithmetic designs pass SYNTH_EXTRA=-nodsp (DSP48E1 inference gives wrong results with this flow).
set -euo pipefail
cd "$(dirname "$0")"
D=$1; shift
PART=xc7a100tcsg324-1
mkdir -p chipdb "$D/build"
sudo docker run --rm -e SYNTH_EXTRA="${SYNTH_EXTRA:-}" -u "$(id -u):$(id -g)" -v "$PWD:/w" -w /w regymm/openxc7 bash -lc "
set -e
DB=/nextpnr-xilinx/xilinx/external/prjxray-db/artix7
if [ ! -f chipdb/$PART.bin ]; then
  echo '== building the chip database (once)'
  python3 /nextpnr-xilinx/xilinx/python/bbaexport.py --device $PART --bba chipdb/$PART.bba
  bbasm -l chipdb/$PART.bba chipdb/$PART.bin && rm chipdb/$PART.bba
fi
cd $D
yosys -q -l build/yosys.log -p 'synth_xilinx -flatten -abc9 -nolutram $SYNTH_EXTRA -arch xc7 -top top; write_json build/top.json' $*
nextpnr-xilinx --chipdb /w/chipdb/$PART.bin --xdc *.xdc --json build/top.json --fasm build/top.fasm --log build/nextpnr.log -q
fasm2frames --part $PART --db-root \$DB build/top.fasm > build/top.frames
xc7frames2bit --part_file \$DB/$PART/part.yaml --part_name $PART --frm_file build/top.frames --output_file build/top.bit
ls -la build/top.bit
"
