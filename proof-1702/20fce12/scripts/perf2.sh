#!/bin/bash
# perf2.sh <build> <scene.sh> <credit on|off> <tag> : one playback from 0, preview paint stats
cd ~/rusuban/openscreen/worker-20261130184055-420b/proof
e() { ./c.sh cdp.mjs eval editor "$1" 2>/dev/null | tail -1; }
./open.sh "$1" "$2"
[ "$3" = on ] && ./credit.sh on close >/dev/null
e "$(cat hook.js)" >/dev/null; e "$(cat stats.js)" >/dev/null
e "(()=>{const b=[...document.querySelectorAll('button')].find(b=>b.getAttribute('aria-label')==='Play');b.click();return 'play'})()" >/dev/null
sleep 16
echo "$4 $(e "$(cat stats.js)")"
