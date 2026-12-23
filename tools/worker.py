#!/usr/bin/env python3
"""NN accelerator worker. Engines: edgetpu (pycoral, *_edgetpu.tflite) or tflite (LiteRT / tflite_runtime CPU, *.tflite).
Protocol (loopback TCP, little endian): req = u32 len | u8 name_len | name | int8 input ; resp = u32 len | u8 status | u64 service_us | int8 output
service_us is measured around Interpreter.invoke() only. Requests are served strictly one at a time (the accelerator is serial)."""
import argparse, os, socket, struct, sys, threading, time
import numpy as np

ap = argparse.ArgumentParser()
ap.add_argument("--engine", required=True, choices=["edgetpu", "tflite"])
ap.add_argument("--models", required=True)
ap.add_argument("--port", type=int, default=7101)
ap.add_argument("--preload", default="")
ap.add_argument("--threads", type=int, default=1)
a = ap.parse_args()
open(os.path.join(a.models, "..", "worker-%d.pid" % a.port), "w").write(str(os.getpid()))

if a.engine == "edgetpu":
    from pycoral.utils.edgetpu import make_interpreter
    def mk(name):
        return make_interpreter("%s/%s_edgetpu.tflite" % (a.models, name))
else:
    try:
        from ai_edge_litert.interpreter import Interpreter
    except ImportError:
        try:
            from tflite_runtime.interpreter import Interpreter
        except ImportError:
            from tensorflow.lite.python.interpreter import Interpreter
    def mk(name):
        try:
            return Interpreter(model_path="%s/%s.tflite" % (a.models, name), num_threads=a.threads)
        except TypeError:
            return Interpreter(model_path="%s/%s.tflite" % (a.models, name))

busy = [0.0]
def watchdog():
    # the USB Edge TPU can wedge inside invoke(); die so that the supervisor loop restarts a clean worker
    while True:
        time.sleep(1.0)
        if busy[0] and time.time() - busy[0] > 20.0:
            print("watchdog: invoke stuck, exiting", flush=True); os._exit(3)
threading.Thread(target=watchdog, daemon=True).start()
cache = {}
def get(name):
    if name not in cache:
        it = mk(name); it.allocate_tensors()
        cache[name] = (it, it.get_input_details()[0]["index"], it.get_output_details()[0]["index"])
    return cache[name]

for n in [x for x in a.preload.split(",") if x]:
    it, i, o = get(n)
    for _ in range(5):
        it.set_tensor(i, np.zeros((1, 64), np.int8)); it.invoke()

def rd(c, n):
    b = b""
    while len(b) < n:
        d = c.recv(n - len(b))
        if not d: raise EOFError
        b += d
    return b

s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", a.port)); s.listen(8)
print("worker ready", a.engine, a.port, flush=True)
while True:
    c, _ = s.accept(); c.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    try:
        while True:
            n = struct.unpack("<I", rd(c, 4))[0]
            r = rd(c, n); nl = r[0]; name = r[1:1 + nl].decode(); x = np.frombuffer(r[1 + nl:], np.int8)
            try:
                it, i, o = get(name)
                it.set_tensor(i, x.reshape(it.get_input_details()[0]["shape"]))
                busy[0] = time.time(); t = time.perf_counter(); it.invoke(); us = int((time.perf_counter() - t) * 1e6); busy[0] = 0.0
                y = it.get_tensor(o)[0].astype(np.int8).tobytes()
                resp = b"\0" + struct.pack("<Q", us) + y
            except Exception as e:
                resp = b"\1" + struct.pack("<Q", 0) + str(e).encode()
            c.sendall(struct.pack("<I", len(resp)) + resp)
    except (EOFError, ConnectionError):
        c.close()
