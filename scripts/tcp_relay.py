#!/usr/bin/env python3
"""Plain TCP relay (functional test of the E8 client only): listen on LISTEN_PORT, forward to TARGET_HOST:TARGET_PORT.
TLS is end to end between the device and the agent; the relay sees only ciphertext.
usage: tcp_relay.py LISTEN_PORT TARGET_HOST TARGET_PORT"""
import socket, sys, threading
lp, th, tp = int(sys.argv[1]), sys.argv[2], int(sys.argv[3])
def pipe(a, b):
    try:
        while (d := a.recv(65536)): b.sendall(d)
    except OSError: pass
    finally:
        for s in (a, b):
            try: s.shutdown(socket.SHUT_RDWR)
            except OSError: pass
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("0.0.0.0", lp)); s.listen(8)
while True:
    c, _ = s.accept(); u = socket.create_connection((th, tp))
    for x in (c, u): x.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    threading.Thread(target=pipe, args=(c, u), daemon=True).start(); threading.Thread(target=pipe, args=(u, c), daemon=True).start()
