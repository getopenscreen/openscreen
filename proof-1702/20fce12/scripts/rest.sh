#!/bin/bash
# rest.sh : the rounds lost with the first lease. Heavy scene, switch off, base/head exports x3;
# sped-up scene: base off, head off, head on; preview frame rate base off / head off / head on x4; preview vs export at 0:18
cd ~/rusuban/openscreen/worker-20261130184055-420b/proof
mkdir -p out; ./xvfb.sh
B=$(readlink -f res-base); H=$(readlink -f res-head)
for r in 4 5 6; do
  ./exp2.sh $B setup.sh off heavy-base-$r >> out/export-times.txt
  ./exp2.sh $H setup.sh off heavy-head-$r >> out/export-times.txt
done
./exp2.sh $B setup2.sh off fast-base-2 >> out/export-times.txt
./exp2.sh $H setup2.sh off fast-head-off-2 >> out/export-times.txt
./exp2.sh $H setup2.sh on fast-head-on-4 >> out/export-times.txt
for r in 8 9 10 11; do
  case $((r % 3)) in 0) o="b ho hn";; 1) o="ho hn b";; 2) o="hn b ho";; esac
  for s in $o; do case $s in
    b) ./perf2.sh $B setup.sh off base-off-$r ;;
    ho) ./perf2.sh $H setup.sh off head-off-$r ;;
    hn) ./perf2.sh $H setup.sh on head-on-$r ;;
  esac >> out/preview-fps.txt; done
done
./pv2.sh $H pve-head-2 > out/pv.txt 2>&1
for p in $(pgrep -f "remote-debugging-port=938[5]"); do kill $p; done
echo rest-done >> out/export-times.txt
