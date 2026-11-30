#!/bin/bash
# exp.sh <tag> : in the open Export dialog, picks 30 fps, clicks Export MP4, waits for out/<tag>-export.mp4, prints wall time
cd ~/rusuban/openscreen/worker-20261130184055-420b/proof
e() { ./c.sh cdp.mjs eval editor "$1" 2>/dev/null | tail -1; }
c() { e "(()=>{const b=[...document.querySelectorAll('button')].find(b=>(b.textContent||'').trim()==='$1');if(!b)return 'none';b.click();return 'ok'})()"; }
c 30 >/dev/null; sleep 1
./c.sh main-eval.mjs "(()=>{const {dialog}=require('electron');dialog.showSaveDialog=async()=>({canceled:false,filePath:'$PWD/out/$1-export.mp4'});return 'stubbed'})()" >/dev/null 2>&1
t0=$(date +%s.%N); c "Export MP4" >/dev/null
for i in $(seq 1 900); do
  s=$(e "document.querySelector('[data-testid=export-show-in-folder]')?'done':(/export failed|error/i.test(document.body.innerText)?'err':'run')")
  case "$s" in *done*|*err*) break;; esac; sleep 1
done
echo "$1 state=$s wall=$(echo "$(date +%s.%N) - $t0" | bc)s size=$(stat -c %s out/$1-export.mp4 2>/dev/null)"
