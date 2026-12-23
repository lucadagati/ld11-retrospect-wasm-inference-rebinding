# openXC7 + LiteX (standard: migen, litex, litedram, litex-boards, pythondata VexRiscv/picolibc...) + GCC RISC-V per il BIOS
FROM regymm/openxc7
USER root
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      gcc-riscv64-unknown-elf git ca-certificates wget iverilog && rm -rf /var/lib/apt/lists/*
RUN python3 -m venv /litex && /litex/bin/pip install --no-cache-dir meson ninja setuptools && \
    mkdir -p /litex/src && cd /litex/src && git clone --depth 1 https://github.com/m-labs/migen migen && \
    wget -q https://raw.githubusercontent.com/enjoy-digital/litex/master/litex_setup.py && \
    /litex/bin/python3 litex_setup.py --init --install --config=standard && \
    chmod -R a+rwX /litex
ENV PATH=/litex/bin:$PATH
# percorsi attesi dalla toolchain yosys+nextpnr di LiteX
RUN mkdir -p /usr/share/nextpnr && ln -s /nextpnr-xilinx/xilinx/external/prjxray-db /usr/share/nextpnr/prjxray-db
