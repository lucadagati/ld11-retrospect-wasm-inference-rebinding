"""Container / native baseline: load an INT8 TFLite MLP with LiteRT and run N inferences (same models as the Wasm functions)."""
import os, sys, time, numpy as np
t0 = time.perf_counter()
from ai_edge_litert.interpreter import Interpreter
name, n = sys.argv[1], int(sys.argv[2])
it = Interpreter(model_path=os.path.join(os.environ.get("R2_LIBRARY", os.path.expanduser("~/r2/state/library")), "%s.tflite" % name), num_threads=1); it.allocate_tensors()
i = it.get_input_details()[0]["index"]; o = it.get_output_details()[0]["index"]
t1 = time.perf_counter()
x = np.zeros((1, 64), np.int8)
for k in range(n):
    it.set_tensor(i, x); it.invoke(); it.get_tensor(o)
t2 = time.perf_counter()
print("%.1f %.1f" % ((t1 - t0) * 1e3, (t2 - t1) * 1e3 / n))
