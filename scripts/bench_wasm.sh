#!/bin/bash
# E1: Wasm-boundary cost per board: g-nn (offload to the native kernel through WASI-NN) vs g-native (kernel compiled into the guest)
cd "$(dirname "$0")/.."
G=guests/wasm
out=data/wasm_overhead.jsonl; : > $out
for h in rpi4 vf2; do
  scp -q $G/g-nn.wasm $G/g-native.wasm $h:~/r2/
  for w in 64 256 1024 2048 4096; do
    n=1500; [ $w -ge 2048 ] && n=300; [ $w -ge 4096 ] && n=100
    for g in g-nn g-native; do
      r=$(ssh $h "cd ~/r2 && ./r2-agent bench-local --wasm $g.wasm --models state/library --model mlp$w --n $n" 2>&1 | tail -1)
      case "$r" in
        "{"*) echo "{\"board\":\"$h\",\"guest\":\"$g\",\"result\":$r}" >> $out;;
        *) echo "{\"board\":\"$h\",\"guest\":\"$g\",\"model\":\"mlp$w\",\"error\":\"compile/run failure (Cranelift riscv64 ICE)\"}" >> $out;;
      esac
    done
  done
done
