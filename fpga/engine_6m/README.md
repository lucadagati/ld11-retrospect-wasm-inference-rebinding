Fast-link variant of ../engine (PREREG D11): same eng.v and eng.xdc, PLL at 48 MHz, UART at 6 Mbaud.
Build: ./build.sh mlp_ld11_6m top.v eng.v (copy ../engine/eng.v and eng.xdc next to top.v).
Host: fpga_worker.py / audit.py --baud 6000000 --mhz 48.
