#!/bin/bash
# pv2.sh <build> <tag> : sped-up scene, credit on, preview at ruler 0:18 (output 9.5 s, inside the credit), then the export of it
cd ~/rusuban/openscreen/worker-20261130184055-420b/proof
t() { ./c.sh cdp.mjs eval editor "[...document.querySelectorAll('*')].filter(n=>!n.childElementCount&&/^\d+:\d\d\.\d+$/.test(n.textContent.trim()))[0].textContent" 2>/dev/null | tail -1; }
./open.sh "$1" setup2.sh
./credit.sh on close
P=$(./c.sh cdp.mjs eval editor "(()=>{const f=s=>[...document.querySelectorAll('*')].find(n=>!n.childElementCount&&n.textContent.trim()===s).getBoundingClientRect();const a=f('0:16'),b=f('0:18');return Math.round(a.x+a.width/2+(b.x-a.x))+' '+Math.round(a.y-12)})()" 2>/dev/null | tail -1 | tr -d '"')
set -- "$1" "$2" $P; x0=$3
for d in 0 1 -1 2 -2 3 -3 4 -4 5 -5; do ./c.sh cdp.mjs click editor $((x0+d)) $4 >/dev/null 2>&1; sleep 3; v=$(t); echo "x=$((x0+d)) y=$4 $v"; [ "$v" = '"0:18.0"' ] && break; done
./grab.sh $2
./credit.sh on
./exp.sh $2
ffmpeg -v error -y -ss 9.5 -i out/$2-export.mp4 -frames:v 1 out/$2-export-9.5.png
