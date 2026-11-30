#!/bin/bash
# run2.sh : the whole #1702 proof, base and head alternated where both run
cd ~/rusuban/openscreen/worker-20261130184055-420b/proof
mkdir -p out; ./xvfb.sh
B=$(readlink -f res-base); H=$(readlink -f res-head)
# 1. Preview frame rate, heavy scene: base off, head off, head with the credit on
for r in 1 2 3; do
  ./perf2.sh $B setup.sh off base-off-$r >> out/preview-fps.txt
  ./perf2.sh $H setup.sh off head-off-$r >> out/preview-fps.txt
  ./perf2.sh $H setup.sh on head-on-$r >> out/preview-fps.txt
done
# 2. In-app export, heavy scene, switch off: base and head, timed and compared
for r in 1 2 3; do
  ./exp2.sh $B setup.sh off heavy-base-$r >> out/export-times.txt
  ./exp2.sh $H setup.sh off heavy-head-$r >> out/export-times.txt
done
# 3. Sped-up end (15-20 s at 2x): base off, head off, head on x3
./exp2.sh $B setup2.sh off fast-base-1 >> out/export-times.txt
./exp2.sh $H setup2.sh off fast-head-off-1 >> out/export-times.txt
for r in 1 2 3; do ./exp2.sh $H setup2.sh on fast-head-on-$r >> out/export-times.txt; done
for p in $(pgrep -f "remote-debugging-port=938[5]"); do kill $p; done
echo run2-done >> out/export-times.txt
