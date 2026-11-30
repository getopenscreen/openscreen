#!/bin/bash
# perf-more.sh : 4 more preview rounds, order rotated each round
cd ~/rusuban/openscreen/worker-20261130184055-420b/proof
B=$(readlink -f res-base); H=$(readlink -f res-head)
for r in 4 5 6 7; do
  case $((r % 3)) in
    0) o="b ho hn";; 1) o="ho hn b";; 2) o="hn b ho";;
  esac
  for s in $o; do case $s in
    b) ./perf2.sh $B setup.sh off base-off-$r ;;
    ho) ./perf2.sh $H setup.sh off head-off-$r ;;
    hn) ./perf2.sh $H setup.sh on head-on-$r ;;
  esac >> out/preview-fps.txt; done
done
for p in $(pgrep -f "remote-debugging-port=938[5]"); do kill $p; done
echo perf-more-done >> out/preview-fps.txt
