#!/bin/bash
# grab.sh <tag> : the preview canvas as shown on screen, to out/<tag>-preview.png, with the playhead time
cd ~/rusuban/openscreen/worker-20261130184055-420b/proof
sleep 6
./c.sh cdp.mjs eval editor "[...document.querySelectorAll('*')].filter(n=>!n.childElementCount&&/^\d+:\d\d\.\d+$/.test(n.textContent.trim()))[0].textContent" 2>/dev/null | tail -1 > out/$1-time.txt
./c.sh cdp.mjs canvas editor out/$1-preview.png 2>/dev/null | tail -1
cat out/$1-time.txt
