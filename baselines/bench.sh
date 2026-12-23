#!/bin/bash
# runs on rpi4: cold start of (a) docker container (b) native python process doing the same first inference
M=$HOME/r2/state/library
out=$HOME/r2/container_bench.jsonl; : > $out
for rep in $(seq 1 20); do
  s=$(date +%s%N); r=$(docker run --rm -v $M:/m r2-litert mlp256 1); e=$(date +%s%N)
  echo "{\"kind\":\"docker\",\"total_ms\":$(( (e-s)/1000000 )),\"load_infer\":\"$r\"}" >> $out
  s=$(date +%s%N); r=$(~/ld7/.venv/bin/python - <<PY
import sys; sys.argv=['x','mlp256','1']; sys.argv[0]='x'
exec(open('$HOME/r2/infer_native.py').read())
PY
); e=$(date +%s%N)
  echo "{\"kind\":\"native-python\",\"total_ms\":$(( (e-s)/1000000 )),\"load_infer\":\"$r\"}" >> $out
done
docker images r2-litert --format '{"image_size":"{{.Size}}"}' >> $out
