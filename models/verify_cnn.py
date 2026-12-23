import sys, os, json, numpy as np
os.environ["TF_CPP_MIN_LOG_LEVEL"]="3"
import tensorflow as tf
D=os.path.join(os.path.dirname(os.path.abspath(__file__)),"out")
for c in [int(a) for a in sys.argv[1:]]:
    it=tf.lite.Interpreter(model_path=f"{D}/cnn{c}.tflite",experimental_op_resolver_type=tf.lite.experimental.OpResolverType.BUILTIN_WITHOUT_DEFAULT_DELEGATES); it.allocate_tensors()
    ii=it.get_input_details()[0]; oo=it.get_output_details()[0]; rng=np.random.default_rng(1); vec=[]
    for t in range(4):
        x=rng.integers(-128,128,(1,32,32,3),dtype=np.int8); it.set_tensor(ii["index"],x); it.invoke(); y=it.get_tensor(oo["index"])[0]
        vec.append({"x":x.reshape(-1).tolist(),"y":y.tolist()})
    json.dump(vec,open(f"{D}/cnn{c}.vec.json","w")); print(c,"vectors")
