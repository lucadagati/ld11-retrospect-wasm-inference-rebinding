"""Check that the R2Q reference integer semantics equal TFLite output (bit exact) -> test vectors for the Rust engine."""
import sys, struct, os, json
import numpy as np
os.environ["TF_CPP_MIN_LOG_LEVEL"]="3"
import tensorflow as tf
D=os.path.join(os.path.dirname(os.path.abspath(__file__)),"out")
def rdiv(a,b): return (a+(1<<(b-1)))>>b if b>0 else a
def mbqm(x,m,sh):
    # TFLite MultiplyByQuantizedMultiplier: x int32, m int32 (Q31), sh exponent (left shift if >0)
    left=max(sh,0); right=max(-sh,0)
    x=x.astype(np.int64)<<left
    prod=x*np.int64(m)
    nudge=np.where(prod>=0,1<<30,1-(1<<30))
    q=prod+nudge; hi=np.where(q>=0,q>>31,-((-q)>>31))
    if right>0:
        mask=(1<<right)-1
        rem=hi&mask; thr=(mask>>1)+(hi<0)
        hi=(hi>>right)+(rem>thr)
    return hi
def load(p):
    b=open(p,"rb").read(); assert b[:4]==b"R2Q1"; n=struct.unpack_from("<I",b,4)[0]; o=8; L=[]
    for _ in range(n):
        i,out,zi,zo,r=struct.unpack_from("<IIiii",b,o); o+=20
        M=np.frombuffer(b,"<i4",out,o); o+=4*out; S=np.frombuffer(b,"<i4",out,o); o+=4*out
        B=np.frombuffer(b,"<i4",out,o); o+=4*out; W=np.frombuffer(b,np.int8,out*i,o).reshape(out,i); o+=out*i
        L.append((i,out,zi,zo,r,M,S,B,W))
    assert o==len(b); return L
def run(L,x):
    a=x.astype(np.int32)
    for (i,out,zi,zo,r,M,S,B,W) in L:
        acc=(a-zi)@W.astype(np.int32).T+B
        y=np.array([mbqm(acc[k:k+1],M[k],S[k])[0] for k in range(out)])+zo
        lo=zo if r else -128
        a=np.clip(y,lo,127).astype(np.int32)
    return a.astype(np.int8)
if __name__=="__main__":
    ws=[int(a) for a in sys.argv[1:]]
    for w in ws:
        it=tf.lite.Interpreter(model_path=f"{D}/mlp{w}.tflite",experimental_op_resolver_type=tf.lite.experimental.OpResolverType.BUILTIN_WITHOUT_DEFAULT_DELEGATES); it.allocate_tensors()
        ii=it.get_input_details()[0]; oo=it.get_output_details()[0]
        L=load(f"{D}/mlp{w}.r2q"); rng=np.random.default_rng(1); bad=0; vec=[]
        for t in range(20):
            x=rng.integers(-128,128,(1,64),dtype=np.int8)
            it.set_tensor(ii["index"],x); it.invoke(); ref=it.get_tensor(oo["index"])[0]
            mine=run(L,x[0]); bad+=int((ref!=mine).sum())
            if t<3: vec.append({"x":x[0].tolist(),"y":ref.tolist()})
        print(w,"mismatches",bad)
        json.dump(vec,open(f"{D}/mlp{w}.vec.json","w"))
