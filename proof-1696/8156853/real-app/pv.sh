#!/bin/bash
# pv.sh <worktree> <tag> : fresh app + scene, seek to ruler 0:11.5 (checked), grab the preview as shown
cd ~/rusuban/openscreen/worker-20261129201353-9064/proof
t() { ./c.sh cdp.mjs eval editor "[...document.querySelectorAll('*')].filter(n=>!n.childElementCount&&/^\d+:\d\d\.\d+$/.test(n.textContent.trim()))[0].textContent" 2>/dev/null | tail -1; }
./restart.sh "$1"; sleep 15
./c.sh cdp.mjs eval hud "(async()=>{await window.electronAPI.setCurrentRecordingSession({screenVideoPath:\"$PWD/rec.mp4\",cursorCaptureMode:\"editable-overlay\",createdAt:Date.now()}); window.electronAPI.switchToEditor(); return 1})()" >/dev/null 2>&1
sleep 15; ./setup.sh >/dev/null; sleep 10
P=$(./c.sh cdp.mjs eval editor "(()=>{const f=s=>[...document.querySelectorAll('*')].find(n=>!n.childElementCount&&n.textContent.trim()===s).getBoundingClientRect();const a=f('0:10'),b=f('0:12');return Math.round(a.x+a.width/2+0.75*(b.x-a.x))+' '+Math.round(a.y-12)})()" 2>/dev/null | tail -1 | tr -d '"')
set -- "$1" "$2" $P; x0=$3
for d in 0 1 -1 2 -2 3 -3 4 -4; do ./c.sh cdp.mjs click editor $((x0+d)) $4 >/dev/null 2>&1; sleep 3; v=$(t); echo "x=$((x0+d)) y=$4 $v"; [ "$v" = '"0:11.5"' ] && break; done
./grab.sh $2
