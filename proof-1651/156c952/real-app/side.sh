#!/bin/bash
# side.sh <worktree> <tag> : fresh app + scene, seek to ruler 11.5 s, grab the preview, export at 1080p30 timed
cd ~/rusuban/openscreen/worker-20261129124942-5cee
e() { ./c.sh cdp.mjs eval editor "$1" 2>/dev/null | tail -1; }
./restart.sh "$1"; sleep 15
./c.sh cdp.mjs eval hud "(async()=>{await window.electronAPI.setCurrentRecordingSession({screenVideoPath:\"$PWD/rec.mp4\",cursorCaptureMode:\"editable-overlay\",createdAt:Date.now()}); window.electronAPI.switchToEditor(); return 1})()" >/dev/null 2>&1
sleep 15; ./setup.sh >/dev/null; sleep 8
./c.sh cdp.mjs click editor 796 575 >/dev/null 2>&1
./grab.sh $2
e "(()=>{const b=[...document.querySelectorAll('button')].find(b=>(b.textContent||'').trim()==='Export');b.click();return 1})()" >/dev/null; sleep 3
./exp.sh $2
