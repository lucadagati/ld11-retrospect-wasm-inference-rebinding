"""Host side of the LD11 FPGA engine (eng.v): R2Q1 reader, bit-exact integer reference, packer and UART client.

Pure Python 3, no dependencies (runs on the Mac mini and on the Linux boards). The integer semantics follow
LD11/r2/crates/r2-core/src/r2q.rs exactly (TFLite fixed-point requantisation, int32 wrap-around).
"""
import os, select, struct, sys, time

LANES = 16
I32 = 1 << 32


def wrap32(v):
    v &= 0xFFFFFFFF
    return v - I32 if v & 0x80000000 else v


# ---------------------------------------------------------------- R2Q1 models
class Layer:
    __slots__ = ("inn", "out", "zin", "zout", "relu", "mult", "shift", "bias", "w")


def load_r2q(path_or_bytes):
    b = path_or_bytes if isinstance(path_or_bytes, (bytes, bytearray)) else open(path_or_bytes, "rb").read()
    if b[:4] != b"R2Q1":
        raise ValueError("not an R2Q1 model (only fully connected models are supported)")
    n = struct.unpack_from("<I", b, 4)[0]; o = 8; L = []
    for _ in range(n):
        l = Layer()
        l.inn, l.out, l.zin, l.zout, r = struct.unpack_from("<IIiii", b, o); o += 20
        l.relu = bool(r)
        l.mult = list(struct.unpack_from("<%di" % l.out, b, o)); o += 4 * l.out
        l.shift = list(struct.unpack_from("<%di" % l.out, b, o)); o += 4 * l.out
        l.bias = list(struct.unpack_from("<%di" % l.out, b, o)); o += 4 * l.out
        l.w = struct.unpack_from("<%db" % (l.out * l.inn), b, o); o += l.out * l.inn
        L.append(l)
    if o != len(b):
        raise ValueError("trailing bytes in model")
    return L


def save_r2q(L):
    b = bytearray(b"R2Q1" + struct.pack("<I", len(L)))
    for l in L:
        b += struct.pack("<IIiii", l.inn, l.out, l.zin, l.zout, int(l.relu))
        b += struct.pack("<%di" % l.out, *l.mult) + struct.pack("<%di" % l.out, *l.shift)
        b += struct.pack("<%di" % l.out, *l.bias) + struct.pack("<%db" % (l.out * l.inn), *l.w)
    return bytes(b)


# ---------------------------------------------------------------- reference (r2q.rs)
def srdhm(a, b):
    if a == -(1 << 31) and b == -(1 << 31):
        return (1 << 31) - 1
    ab = a * b
    t = ab + ((1 << 30) if ab >= 0 else 1 - (1 << 30))
    q = abs(t) >> 31                       # i64 division by 2^31 truncates toward zero
    return wrap32(q if t >= 0 else -q)


def rdivpot(x, e):
    if e == 0:
        return x
    mask = wrap32((1 << e) - 1)
    rem = x & mask
    thr = (mask >> 1) + (1 if x < 0 else 0)
    return (x >> e) + (1 if rem > thr else 0)


def mbqm(x, m, sh):
    left, right = max(sh, 0), max(-sh, 0)
    return rdivpot(srdhm(wrap32(x << left), m), right)


def ref_layer(l, x):
    lo = l.zout if l.relu else -128
    xs = [v - l.zin for v in x]
    y = []
    for o in range(l.out):
        row = l.w[o * l.inn:(o + 1) * l.inn]
        acc = wrap32(l.bias[o] + sum(a * b for a, b in zip(row, xs)))
        v = mbqm(acc, l.mult[o], l.shift[o]) + l.zout
        y.append(max(lo, min(127, v)))
    return y


def ref_infer(L, x):
    a = list(x)
    for l in L:
        a = ref_layer(l, a)
    return a


# ---------------------------------------------------------------- packing for eng.v
CAP = dict(wd=20480, act=1024, ch=2048, layers=4)


def plan(L, cap=CAP):
    """Lane offsets, channel offsets and capacity check. Returns (woff, coff, lane_depth, channels)."""
    if not 1 <= len(L) <= cap["layers"]:
        raise ValueError("%d layers (engine: 1..%d)" % (len(L), cap["layers"]))
    woff, coff, w, c = [], [], 0, 0
    for i, l in enumerate(L):
        if i and l.inn != L[i - 1].out:
            raise ValueError("layer %d input %d != previous output %d" % (i, l.inn, L[i - 1].out))
        if max(l.inn, l.out) > cap["act"]:
            raise ValueError("layer %d is %dx%d, activation buffer is %d" % (i, l.inn, l.out, cap["act"]))
        woff.append(w); coff.append(c)
        w += -(-l.out // LANES) * l.inn; c += l.out
    if w > cap["wd"]:
        raise ValueError("weights need %d bytes per lane, engine has %d" % (w, cap["wd"]))
    if c > cap["ch"]:
        raise ValueError("%d output channels, engine has %d" % (c, cap["ch"]))
    return woff, coff, w, c


def fits(L, cap=CAP):
    try:
        plan(L, cap); return True
    except ValueError:
        return False


def _cmd(c, addr, data):
    return bytes([ord(c)]) + struct.pack("<I", addr)[:3] + struct.pack("<I", len(data))[:3] + bytes(data)


def pack(L, cap=CAP, chunk=4096):
    """Command stream that loads a model: list of byte strings, each answered by b'k'."""
    woff, coff, _, _ = plan(L, cap)
    cmds, cfg = [], bytearray(64)
    for i, l in enumerate(L):
        p = -(-l.out // LANES)
        struct.pack_into("<HHHbbBBHH", cfg, 16 * i, l.inn, l.out, p, l.zin, l.zout, int(l.relu),
                         int(i == len(L) - 1), woff[i], coff[i])
        wb = bytearray(p * l.inn * LANES)       # lane c, address woff + pass*in + j  ->  byte (pass*in + j)*16 + c
        for o in range(l.out):
            ps, c = divmod(o, LANES)
            base = ps * l.inn * LANES + c
            row = l.w[o * l.inn:(o + 1) * l.inn]
            for j in range(l.inn):
                wb[base + j * LANES] = row[j] & 0xFF
        for s in range(0, len(wb), chunk * LANES):
            cmds.append(_cmd("W", woff[i] + s // LANES, wb[s:s + chunk * LANES]))
        cmds.append(_cmd("B", coff[i], struct.pack("<%di" % l.out, *l.bias)))
        cmds.append(_cmd("M", coff[i], struct.pack("<%di" % l.out, *l.mult)))
        cmds.append(_cmd("S", coff[i], struct.pack("<%db" % l.out, *[max(-128, min(127, s)) for s in l.shift])))
    cmds.append(_cmd("C", 0, cfg))
    return cmds


# ---------------------------------------------------------------- UART client
DEFAULT_DEV = "/dev/cu.usbserial-210398AE93601" if sys.platform == "darwin" else "/dev/ttyUSB1"


def _ftdi_latency_darwin(ms, port=2, vid=0x0403, pid=0x6010):
    """macOS: the Apple FTDI driver keeps the 16 ms default latency timer and offers no knob. Send the FTDI vendor
    request SET_LATENCY_TIMER (0x09) for channel B (wIndex 2) on endpoint 0 via libusb, which works while the driver
    keeps the serial port; must run after the port is opened. Measured 2026-12-23: round trip 16.0 -> 1.0 ms (mlp256).
    Returns the timer read back in ms, or None if pyusb/libusb are not available (then the default stays)."""
    try:
        import usb.core, usb.backend.libusb1 as B
        lib = next((p for p in ("/opt/homebrew/lib/libusb-1.0.0.dylib", "/usr/local/lib/libusb-1.0.0.dylib") if os.path.exists(p)), None)
        be = B.get_backend(find_library=(lambda x: lib) if lib else None)
        dev = usb.core.find(idVendor=vid, idProduct=pid, backend=be)
        if dev is None:
            return None
        dev.ctrl_transfer(0x40, 0x09, ms, port, None)
        return dev.ctrl_transfer(0xC0, 0x0A, 0, port, 1)[0]
    except Exception as e:
        print("warning: FTDI latency timer not set (%s); calls will take ~16 ms" % e, file=sys.stderr)
        return None


def _usbfs_node(tty):
    """Linux: usbfs node (/dev/bus/usb/BBB/DDD) and FTDI port index (interface + 1) of a ttyUSB device."""
    d = os.path.realpath("/sys/class/tty/%s/device" % os.path.basename(os.path.realpath(tty)))
    if not os.path.exists(os.path.join(d, "bInterfaceNumber")):   # device -> .../1-1.3.2:1.1/ttyUSB2 (usb-serial port)
        d = os.path.dirname(d)
    port = int(open(os.path.join(d, "bInterfaceNumber")).read(), 16) + 1
    u = os.path.dirname(d)
    bus, dev = int(open(os.path.join(u, "busnum")).read()), int(open(os.path.join(u, "devnum")).read())
    return "/dev/bus/usb/%03d/%03d" % (bus, dev), port


def _ftdi_vendor_linux(tty, req, value):
    """Send an FTDI vendor request (OUT, recipient device) through USBDEVFS_CONTROL. Needs write access to the
    usbfs node (group plugdev on the boards), not root, and leaves ftdi_sio attached."""
    import ctypes, fcntl
    class Ctrl(ctypes.Structure):
        _fields_ = [("bRequestType", ctypes.c_uint8), ("bRequest", ctypes.c_uint8), ("wValue", ctypes.c_uint16),
                    ("wIndex", ctypes.c_uint16), ("wLength", ctypes.c_uint16), ("timeout", ctypes.c_uint32),
                    ("data", ctypes.c_void_p)]
    node, port = _usbfs_node(tty)
    fd = os.open(node, os.O_RDWR)
    try:
        fcntl.ioctl(fd, (3 << 30) | (ctypes.sizeof(Ctrl) << 16) | (ord("U") << 8), Ctrl(0x40, req, value, port, 0, 1000, None))
    finally:
        os.close(fd)


def _set_baud_linux(fd, baud):
    """Any baud rate on Linux (termios2, BOTHER), e.g. 6 Mbaud, which has no Bnnn constant."""
    import fcntl
    TCGETS2, TCSETS2, CBAUD, BOTHER = 0x802C542A, 0x402C542B, 0o010017, 0o010000
    b = bytearray(fcntl.ioctl(fd, TCGETS2, bytes(44)))
    cflag = struct.unpack_from("<I", b, 8)[0]
    struct.pack_into("<I", b, 8, (cflag & ~CBAUD) | BOTHER); struct.pack_into("<II", b, 36, baud, baud)
    fcntl.ioctl(fd, TCSETS2, bytes(b))


class Engine:
    def __init__(self, dev=DEFAULT_DEV, baud=2000000, mhz=50.0, evchar=True):
        """baud/mhz: 2 Mbaud and 50 MHz for mlp_ld11/build/top.bit, 6 Mbaud and 48 MHz for mlp_ld11_6m.
        evchar: FTDI event character 0x00 (see infer); falls back to the latency timer if it cannot be set."""
        import termios
        self.mhz = mhz; self.pending = 0; self.evchar = False
        self.fd = fd = os.open(dev, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
        t = termios.tcgetattr(fd); t[0] = t[1] = t[3] = 0; t[2] = termios.CS8 | termios.CREAD | termios.CLOCAL
        t[6][termios.VMIN] = 0; t[6][termios.VTIME] = 0
        if sys.platform == "darwin":
            t[4] = t[5] = termios.B115200; termios.tcsetattr(fd, termios.TCSANOW, t)
            import fcntl
            fcntl.ioctl(fd, 0x80045402, struct.pack("<I", baud))        # IOSSIOSPEED: any baud rate
            self.latency_ms = _ftdi_latency_darwin(1)                    # 16 ms -> 1 ms (None if pyusb/libusb missing)
        else:
            sp = getattr(termios, "B%d" % baud, None)
            t[4] = t[5] = sp or termios.B115200; termios.tcsetattr(fd, termios.TCSANOW, t)
            if sp is None:
                _set_baud_linux(fd, baud)
            # FTDI latency timer 16 ms -> 1 ms. sysfs needs root; ASYNC_LOW_LATENCY (TIOCSSERIAL, allowed to the
            # owner of the tty) makes ftdi_sio set it to 1 ms as well. `dev` may be a /dev/serial/by-id symlink.
            lt = "/sys/bus/usb-serial/devices/%s/latency_timer" % os.path.basename(os.path.realpath(dev))
            try:
                open(lt, "w").write("1")
            except OSError:
                try:
                    import fcntl
                    buf = bytearray(fcntl.ioctl(fd, 0x541E, bytes(128)))  # TIOCGSERIAL
                    fl = struct.unpack_from("<i", buf, 16)[0] | (1 << 13)  # serial_struct.flags |= ASYNC_LOW_LATENCY
                    struct.pack_into("<i", buf, 16, fl); fcntl.ioctl(fd, 0x541F, bytes(buf))  # TIOCSSERIAL
                except OSError as e:
                    print("warning: FTDI latency timer not set (%s); calls will take ~16 ms" % e, file=sys.stderr)
            try:
                self.latency_ms = int(open(lt).read())
            except (OSError, ValueError):
                self.latency_ms = None
        if evchar:
            # Every inference response ends with the two upper bytes of the 32-bit cycle count, 0x00 for every model
            # that fits (< 2^16 cycles; mlp512 takes 24 920). With the event character 0x00 the bridge sends its buffer as soon as such a
            # byte arrives instead of after the latency timer (>= 1 ms); infer() then stops at the first of the two
            # and takes the second at the start of the next response. Measured on the VisionFive 2 (2026-12-24, 2 Mbaud):
            # mlp512 1.997 -> 1.045 ms, mlp64 0.997 -> 0.593 ms, outputs unchanged (1000/1000 per model).
            try:
                if sys.platform == "darwin":
                    import usb.core
                    usb.core.find(idVendor=0x0403, idProduct=0x6010).ctrl_transfer(0x40, 0x06, 0x100, 2, None)
                else:
                    _ftdi_vendor_linux(dev, 0x06, 0x100)
                self.evchar = True
            except Exception as e:
                print("warning: FTDI event character not set (%s); latency timer applies" % e, file=sys.stderr)
        time.sleep(0.05); termios.tcflush(fd, termios.TCIOFLUSH)
        self.model = None

    def close(self):
        os.close(self.fd)

    def _wr(self, b):
        while b:
            try:
                k = os.write(self.fd, b); b = b[k:]
            except BlockingIOError:
                select.select([], [self.fd], [], 0.05)

    def _rd(self, n, to=2.0):
        b, end = b"", time.time() + to
        while len(b) < n:
            left = end - time.time()
            if left <= 0:
                raise TimeoutError("expected %d bytes, got %d (%r)" % (n, len(b), b))
            r, _, _ = select.select([self.fd], [], [], min(left, 0.05))
            if r:
                b += os.read(self.fd, n - len(b))
        return b

    def _drain(self):
        if self.pending:
            r = self._rd(self.pending); self.pending = 0
            if any(r): raise RuntimeError("stream out of step (%r)" % r)

    def probe(self):
        self._drain(); self._wr(b"P"); r = self._rd(9)
        if r[:2] != b"K\x02":
            raise RuntimeError("LD11 engine not found (got %r)" % r)
        lanes, wd, act, ch = struct.unpack("<BHHH", r[2:])
        return dict(lanes=lanes, wd=wd, act=act, ch=ch, layers=4)

    def load(self, L, name=None):
        """Load a model; returns the load time in seconds."""
        self._drain(); t0 = time.perf_counter()
        for c in pack(L):
            self._wr(c)
            if self._rd(1, 10) != b"k":
                raise RuntimeError("load not acknowledged")
        self.model, self.L = name, L
        self.in0, self.nout = L[0].inn, L[-1].out
        return time.perf_counter() - t0

    def infer(self, x):
        """x: sequence of int8 values. Returns (y list of int8, engine cycles)."""
        self._wr(b"I" + struct.pack("<%db" % self.in0, *x))
        if not self.evchar:
            r = self._rd(self.nout + 4)
            return list(struct.unpack("<%db" % self.nout, r[:self.nout])), struct.unpack("<I", r[self.nout:])[0]
        r = self._rd(self.pending + self.nout + 3)
        if any(r[:self.pending]): raise RuntimeError("stream out of step (%r)" % r)
        r = r[self.pending:]; self.pending = 1
        return list(struct.unpack("<%db" % self.nout, r[:self.nout])), struct.unpack("<I", r[self.nout:] + b"\0")[0]
