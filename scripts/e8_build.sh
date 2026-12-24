#!/bin/bash
# Build the ESP32 device-tier client (E8) on the server, in the official ESP-IDF image.
# The device identity comes from the controller state (r2-ctl device-new esp32) and is never committed.
set -euo pipefail
cd "$(dirname "$0")/../device/esp32-client"
mkdir -p ident; cp ../../.run/ctl/devices/esp32/key.pk8 ../../.run/ctl/devices/esp32/cert.der ident/; chmod 600 ident/key.pk8
sudo docker run --rm -v "$PWD":/project -w /project -e HOME=/tmp espressif/idf:v5.4.1 bash -lc '
  set -e
  [ -f sdkconfig ] || idf.py set-target esp32 > /dev/null
  idf.py reconfigure > /dev/null
  U=managed_components/wolfssl__wolfssl/include/user_settings.h
  # pinning needs the peer certificate after the handshake (r2 E8); appended once, after the stock settings
  grep -q "r2 E8" $U || printf "\n/* r2 E8 */\n#ifndef KEEP_PEER_CERT\n#define KEEP_PEER_CERT\n#endif\n" >> $U
  idf.py build 2>&1 | grep -E "error|warning: implicit|Project build complete|bytes|FAILED" | head -40'
sudo chown -R "$(id -u):$(id -g)" .
