"""FTDI event character test (LD11 FPGA engine, Linux).

Every inference response of the engine ends with the most significant byte of the 32-bit cycle count, which is 0x00
for every model that fits (cycles < 2^24). With the FTDI event character set to 0x00 the bridge sends its buffer to the
host as soon as that byte arrives, instead of waiting for the latency timer (1 ms at best). No bitstream change.

usage: python3 -I evchar_test.py <usbfs dev, e.g. /dev/bus/usb/001/004> <tty> <model.r2q> [n] [vectors_in.bin vectors_exp.bin]
Sends SET_EVENT_CHAR (vendor request 0x06, channel B = wIndex 2) through USBDEVFS_CONTROL, which needs only write
access to the usbfs node (group plugdev), not root and not detaching ftdi_sio.
"""
import ctypes, fcntl, os, struct, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import r2fpga

def ioc_rw(t, nr, size): return (3 << 30) | (size << 16) | (ord(t) << 8) | nr

class Ctrl(ctypes.Structure):
    _fields_ = [("bRequestType", ctypes.c_uint8), ("bRequest", ctypes.c_uint8), ("wValue", ctypes.c_uint16),
                ("wIndex", ctypes.c_uint16), ("wLength", ctypes.c_uint16), ("timeout", ctypes.c_uint32),
                ("data", ctypes.c_void_p)]

def ftdi_vendor(usbdev, req, value, index=2):
    fd = os.open(usbdev, os.O_RDWR)
    try:
        c = Ctrl(0x40, req, value, index, 0, 1000, None)
        fcntl.ioctl(fd, ioc_rw("U", 0, ctypes.sizeof(Ctrl)), c)
    finally:
        os.close(fd)

def set_event_char(usbdev, ch, on=True):
    ftdi_vendor(usbdev, 0x06, (ch & 0xFF) | (0x100 if on else 0))

class Fast:
    """Reads a response up to the third cycle byte (0x00, flushed at once by the event character); the fourth byte,
    always 0x00, is consumed at the start of the next read, so the stream stays aligned."""
    def __init__(self, E): self.E, self.pending = E, 0
    def infer(self, x):
        E = self.E
        E._wr(b"I" + struct.pack("<%db" % E.in0, *x))
        r = E._rd(self.pending + E.nout + 3)
        if self.pending: assert r[0] == 0, r
        r = r[self.pending:]; self.pending = 1
        return list(struct.unpack("<%db" % E.nout, r[:E.nout])), struct.unpack("<I", r[E.nout:] + b"\0")[0]

def bench(E, X, n):
    t = []
    for i in range(n):
        x = X[i % len(X)]
        t0 = time.perf_counter(); y, cyc = E.infer(x); t.append((time.perf_counter() - t0) * 1e6)
    t.sort()
    return t[len(t) // 2], t[int(len(t) * 0.99)], cyc

def main():
    usbdev, tty, model = sys.argv[1:4]
    n = int(sys.argv[4]) if len(sys.argv) > 4 else 500
    L = r2fpga.load_r2q(model)
    E = r2fpga.Engine(tty)
    print("probe", E.probe(), "latency_timer_ms", getattr(E, "latency_ms", None), flush=True)
    print("load_s %.2f" % E.load(L, os.path.basename(model)), flush=True)
    import random
    rnd = random.Random(7)
    X = [[rnd.randint(-128, 127) for _ in range(E.in0)] for _ in range(64)]
    ref = [r2fpga.ref_infer(L, x) for x in X]
    set_event_char(usbdev, 0, on=False)
    p50a, p99a, cyc = bench(E, X, n)
    print("timer   p50_us %.0f p99_us %.0f cycles %d" % (p50a, p99a, cyc), flush=True)
    set_event_char(usbdev, 0x00, on=True)
    p50b, p99b, _ = bench(E, X, n)
    print("evchar  p50_us %.0f p99_us %.0f" % (p50b, p99b), flush=True)
    F = Fast(E)
    p50c, p99c, _ = bench(F, X, n)
    print("evchar+skip p50_us %.0f p99_us %.0f" % (p50c, p99c), flush=True)
    bad = sum(1 for x, r in zip(X, ref) if F.infer(x)[0] != list(r))
    print("exact %d/%d" % (len(X) - bad, len(X)), flush=True)
    if len(sys.argv) > 6:
        xin, xexp = open(sys.argv[5], "rb").read(), open(sys.argv[6], "rb").read()
        k, m = E.in0, E.nout; nv = len(xin) // k; bad = 0
        for i in range(nv):
            y, _ = F.infer(struct.unpack("<%db" % k, xin[i * k:(i + 1) * k]))
            bad += y != list(struct.unpack("<%db" % m, xexp[i * m:(i + 1) * m]))
        print("audit %d/%d" % (nv - bad, nv), flush=True)
    E.close()

if __name__ == "__main__":
    main()
