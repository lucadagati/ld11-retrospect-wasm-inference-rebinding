#!/bin/bash
# Build the ESP32 device-tier client (E8) on the server, in the official ESP-IDF image.
# The device identity comes from the controller state (r2-ctl device-new esp32) and is never committed.
set -euo pipefail
cd "$(dirname "$0")/../device/esp32-client"
mkdir -p ident; cp ../../.run/ctl/devices/esp32/cert.der ident/
# ring writes Ed25519 keys as PKCS#8 v2 with the public key in [1], which wolfSSL (and OpenSSL 3.0) reject:
# re-encode the same 32-byte seed as a plain PKCS#8 v1 key (RFC 8410)
python3 - <<'PY'
d = open('../../.run/ctl/devices/esp32/key.pk8', 'rb').read()
assert d[:16] == bytes.fromhex('3051020101300506032b657004220420') or d[:16] == bytes.fromhex('302e020100300506032b657004220420'), 'unexpected key format'
open('ident/key.pk8', 'wb').write(bytes.fromhex('302e020100300506032b657004220420') + d[16:48])
PY
chmod 600 ident/key.pk8
sudo docker run --rm -v "$PWD":/project -w /project -e HOME=/tmp espressif/idf:v5.4.1 bash -lc '
  set -e
  [ -f sdkconfig ] || idf.py set-target esp32 > /dev/null
  idf.py reconfigure > /dev/null
  U=managed_components/wolfssl__wolfssl/include/user_settings.h
  # pinning needs the peer certificate after the handshake (r2 E8); appended once, after the stock settings
  grep -q "r2 E8" $U || printf "\n/* r2 E8 */\n#ifndef KEEP_PEER_CERT\n#define KEEP_PEER_CERT\n#endif\n" >> $U
  idf.py build 2>&1 | grep -E "error|warning: implicit|Project build complete|bytes|FAILED" | head -40'
sudo chown -R "$(id -u):$(id -g)" .
