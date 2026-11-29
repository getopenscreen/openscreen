#!/bin/bash
# real.sh : base/head alternated. Preview fps (perf.sh) x4 each, then preview at 0:11.5 + in-app export timed x3 each.
cd ~/rusuban/openscreen/worker-20261129201353-9064/proof
mkdir -p out
B=$(readlink -f res-base); H=$(readlink -f res-head)
for r in 1 2 3 4; do for s in base head; do
  [ $s = base ] && p=$B || p=$H
  ./perf.sh $p $s-$r >> out/preview-fps.txt
done; done
e() { ./c.sh cdp.mjs eval editor "$1" 2>/dev/null | tail -1; }
for r in 1 2 3; do for s in base head; do
  [ $s = base ] && p=$B || p=$H
  ./pv.sh $p $s-$r >> out/pv.txt
  e "(()=>{const b=[...document.querySelectorAll('button')].find(b=>(b.textContent||'').trim()==='Export');b.click();return 1})()" >/dev/null; sleep 3
  ./exp.sh $s-$r >> out/export-times.txt
done; done
for p in $(pgrep -f "remote-debugging-port=938[5]"); do kill $p; done
echo real-done >> out/export-times.txt
