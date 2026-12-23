"""Build the INT8 CNN family (32x32x3 input; three 3x3 stride-2 convolutions; flatten; dense 16): tflite, edgetpu, and R2Q2 for the native engine.
R2Q2: magic 'R2Q2', u32 nops; op: u8 kind (1=conv,2=fc) then fields; conv: u32 H,W,Cin,Cout,KH,KW,stride, i32 zin,zout,relu, [Cout]mult,[Cout]shift,[Cout]bias, weights int8 [Cout][KH][KW][Cin]."""
import sys, struct, math, subprocess, os
import numpy as np
os.environ["TF_CPP_MIN_LOG_LEVEL"] = "3"
import tensorflow as tf
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out"); os.makedirs(OUT, exist_ok=True)
CS = [int(a) for a in sys.argv[1:]] or [8, 16, 32, 64, 128]

def qmul(real):
    if real == 0: return 0, 0
    m, e = math.frexp(real); q = int(round(m * (1 << 31)))
    if q == (1 << 31): q //= 2; e += 1
    return q, e

def build(c):
    rng = np.random.default_rng(c)
    m = tf.keras.Sequential([tf.keras.layers.Input(batch_shape=(1, 32, 32, 3)),
        tf.keras.layers.Conv2D(c, 3, strides=2, padding="same", activation="relu"),
        tf.keras.layers.Conv2D(2 * c, 3, strides=2, padding="same", activation="relu"),
        tf.keras.layers.Conv2D(4 * c, 3, strides=2, padding="same", activation="relu"),
        tf.keras.layers.Reshape((16 * 4 * c,)), tf.keras.layers.Dense(16)])
    for l in m.layers:
        ws = l.get_weights()
        if ws: l.set_weights([rng.normal(0, 1 / np.sqrt(np.prod(ws[0].shape[:-1])), ws[0].shape).astype("f4"), rng.normal(0, .1, ws[1].shape).astype("f4")])
    rep = rng.normal(0, 1, (128, 1, 32, 32, 3)).astype("f4")
    cv = tf.lite.TFLiteConverter.from_keras_model(m)
    cv.optimizations = [tf.lite.Optimize.DEFAULT]; cv.representative_dataset = lambda: ([r] for r in rep)
    cv.target_spec.supported_ops = [tf.lite.OpsSet.TFLITE_BUILTINS_INT8]; cv.inference_input_type = tf.int8; cv.inference_output_type = tf.int8
    return cv.convert()

def to_r2q2(tfl):
    it = tf.lite.Interpreter(model_content=tfl, experimental_op_resolver_type=tf.lite.experimental.OpResolverType.BUILTIN_WITHOUT_DEFAULT_DELEGATES); it.allocate_tensors()
    det = {d["index"]: d for d in it.get_tensor_details()}; ops = []
    for op in it._get_ops_details():
        name = op["op_name"]
        print("op", name, len(op["inputs"]), flush=True)
        if name in ("RESHAPE", "QUANTIZE", "DEQUANTIZE", "SHAPE", "STRIDED_SLICE", "PACK"): continue
        xi, wi, bi = op["inputs"][:3]; oi = op["outputs"][0]; x, wt, o = det[xi], det[wi], det[oi]
        W = it.get_tensor(wi).astype(np.int8); B = it.get_tensor(bi).astype(np.int32)
        sx, zx = x["quantization"]; so, zo = o["quantization"]
        sw = np.array(wt["quantization_parameters"]["scales"], "f8")
        if len(sw) == 1: sw = np.repeat(sw, W.shape[0])
        M = [qmul(float(sx) * float(s) / float(so)) for s in sw]
        if name == "CONV_2D":
            h, w, cin = x["shape"][1:4]; cout, kh, kw, _ = W.shape
            ops.append(dict(kind=1, dims=(h, w, cin, cout, kh, kw, 2), zin=int(zx), zout=int(zo), relu=1, W=W, B=B, M=M))
        elif name == "FULLY_CONNECTED":
            ops.append(dict(kind=2, dims=(W.shape[1], W.shape[0]), zin=int(zx), zout=int(zo), relu=0, W=W, B=B, M=M))
        else: raise SystemExit("unexpected op " + name)
    b = bytearray(b"R2Q2" + struct.pack("<I", len(ops)))
    for o in ops:
        b += struct.pack("<B", o["kind"]) + struct.pack("<%dI" % len(o["dims"]), *o["dims"]) + struct.pack("<iii", o["zin"], o["zout"], o["relu"])
        b += np.array([m for m, s in o["M"]], "<i4").tobytes() + np.array([s for m, s in o["M"]], "<i4").tobytes() + o["B"].astype("<i4").tobytes() + o["W"].tobytes()
    return bytes(b)

for c in CS:
    tfl = build(c); p = f"{OUT}/cnn{c}"
    open(p + ".tflite", "wb").write(tfl); open(p + ".r2q", "wb").write(to_r2q2(tfl))
    subprocess.run(["edgetpu_compiler", "-m", "13", "-s", "-o", OUT, p + ".tflite"], capture_output=True, text=True)
    print(c, len(tfl), "edgetpu" if os.path.exists(p + "_edgetpu.tflite") else "NO-EDGETPU", flush=True)
