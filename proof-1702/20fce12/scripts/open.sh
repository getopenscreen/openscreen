#!/bin/bash
# open.sh <build> <scene.sh> : fresh profile and app, the reference take (screen, webcam, cursor) handed to the editor, then the scene
cd ~/rusuban/openscreen/worker-20261130184055-420b/proof
./restart.sh "$1"; sleep 15
./c.sh cdp.mjs eval hud "(async()=>{await window.electronAPI.setCurrentRecordingSession({screenVideoPath:\"$PWD/rec.mp4\",webcamVideoPath:\"$PWD/cam.mp4\",cursorCaptureMode:\"editable-overlay\",createdAt:Date.now()}); window.electronAPI.switchToEditor(); return 1})()" >/dev/null 2>&1
sleep 25; ./$2 >/dev/null; sleep 8
