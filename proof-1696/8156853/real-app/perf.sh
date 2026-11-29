#!/bin/bash
# perf.sh <worktree> <tag> : fresh app, the heavy cut scene, one playback from 0, preview paint stats
cd ~/rusuban/openscreen/worker-20261129201353-9064/proof
e() { ./c.sh cdp.mjs eval editor "$1" 2>/dev/null | tail -1; }
./restart.sh "$1"; sleep 15
./c.sh cdp.mjs eval hud "(async()=>{await window.electronAPI.setCurrentRecordingSession({screenVideoPath:\"$PWD/rec.mp4\",cursorCaptureMode:\"editable-overlay\",createdAt:Date.now()}); window.electronAPI.switchToEditor(); return 1})()" >/dev/null 2>&1
sleep 15; ./setup.sh >/dev/null; sleep 8
e "$(cat hook.js)" >/dev/null; e "$(cat stats.js)" >/dev/null
e "(()=>{const b=[...document.querySelectorAll('button')].find(b=>b.getAttribute('aria-label')==='Play');b.click();return 'play'})()" >/dev/null
sleep 16
echo "$2 $(e "$(cat stats.js)")"
