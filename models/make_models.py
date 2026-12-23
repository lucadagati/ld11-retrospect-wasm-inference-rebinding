"""Build the INT8 MLP workload family: tflite (CPU/LiteRT), edgetpu tflite, and R2Q (native engine).

R2Q layout (little endian): magic 'R2Q1', u32 nlayers, then per layer:
 u32 in, u32 out, i32 in_zp, i32 out_zp, i32 relu, [out] i32 mult, [out] i32 shift, [out] i32 bias, [out*in] i8 w
 (mult/shift per output channel = TFLite fixed-point requantisation, so the native engine is bit-exact).
"""
import sys, struct, math, subprocess, os
import numpy as np
os.environ["TF_CPP_MIN_LOG_LEVEL"] = "3"
import tensorflow as tf

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out")
os.makedirs(OUT, exist_ok=True)
IN, NOUT = 64, 16
WIDTHS = [int(a) for a in sys.argv[1:]] or [64, 128, 256, 512, 1024, 2048]

def qmul(real):
    if real == 0: return 0, 0
    m, e = math.frexp(real)          # real = m * 2**e, m in [0.5,1)
    q = int(round(m * (1 << 31)))
    if q == (1 << 31): q //= 2; e += 1
    return q, e

def build(w):
    rng = np.random.default_rng(w)
    m = tf.keras.Sequential([
        tf.keras.layers.Input((IN,)),
        tf.keras.layers.Dense(w, activation="relu"),
        tf.keras.layers.Dense(w, activation="relu"),
        tf.keras.layers.Dense(NOUT)])
    for l in m.layers:
        k, b = l.get_weights()
        l.set_weights([rng.normal(0, 1/np.sqrt(k.shape[0]), k.shape).astype("f4"), rng.normal(0, .1, b.shape).astype("f4")])
    rep = rng.normal(0, 1, (256, IN)).astype("f4")
    c = tf.lite.TFLiteConverter.from_keras_model(m)
    c.optimizations = [tf.lite.Optimize.DEFAULT]
    c.representative_dataset = lambda: ([rep[i:i+1]] for i in range(len(rep)))
    c.target_spec.supported_ops = [tf.lite.OpsSet.TFLITE_BUILTINS_INT8]
    c.inference_input_type = tf.int8; c.inference_output_type = tf.int8
    return c.convert()

def to_r2q(tfl):
    it = tf.lite.Interpreter(model_content=tfl, experimental_op_resolver_type=tf.lite.experimental.OpResolverType.BUILTIN_WITHOUT_DEFAULT_DELEGATES); it.allocate_tensors()
    det = {d["index"]: d for d in it.get_tensor_details()}
    # ops: FULLY_CONNECTED chain
    ops = it._get_ops_details()
    layers = []
    for op in ops:
        if op["op_name"] != "FULLY_CONNECTED": raise SystemExit("unexpected op " + op["op_name"])
        xi, wi, bi = op["inputs"][:3]; oi = op["outputs"][0]
        x, wt, bt, o = det[xi], det[wi], det[bi], det[oi]
        W = it.get_tensor(wi).astype(np.int8); B = it.get_tensor(bi).astype(np.int32)
        sx, zx = x["quantization"]; so, zo = o["quantization"]
        sw = np.array(wt["quantization_parameters"]["scales"], dtype="f8")
        if len(sw) == 1: sw = np.repeat(sw, W.shape[0])
        mults = [qmul(float(sx) * float(s) / float(so)) for s in sw]
        relu = 1 if (op.get("op_name") and False) else 0
        layers.append(dict(inn=W.shape[1], out=W.shape[0], zin=int(zx), zout=int(zo), W=W, B=B, M=mults))
    # relu is fused: detect via output zp clamp is hard; read builtin options through activation of 1st two layers
    for i, L in enumerate(layers): L["relu"] = 1 if i < len(layers) - 1 else 0
    b = bytearray(b"R2Q1" + struct.pack("<I", len(layers)))
    for L in layers:
        b += struct.pack("<IIiii", L["inn"], L["out"], L["zin"], L["zout"], L["relu"])
        b += np.array([m for m, s in L["M"]], "<i4").tobytes() + np.array([s for m, s in L["M"]], "<i4").tobytes()
        b += L["B"].astype("<i4").tobytes() + L["W"].tobytes()
    return bytes(b)

for w in WIDTHS:
    tfl = build(w)
    p = f"{OUT}/mlp{w}"
    open(p + ".tflite", "wb").write(tfl)
    open(p + ".r2q", "wb").write(to_r2q(tfl))
    r = subprocess.run(["edgetpu_compiler", "-m", "13", "-s", "-o", OUT, p + ".tflite"], capture_output=True, text=True)
    ok = os.path.exists(p + "_edgetpu.tflite")
    print(w, len(tfl), "edgetpu" if ok else "NO-EDGETPU", (r.stdout.split("Operations successfully mapped")[0][-0:] if False else ""))
