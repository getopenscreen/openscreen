#!/bin/bash
# setup.sh : the proof's heavy cut scene on the open project (same as the harness: 1-5 s and 11-18.5 s)
cd ~/rusuban/openscreen/worker-20261130184055-420b/proof
m() { ./c.sh mcps.mjs "$@" 2>&1 | grep -v -i "warning\|await\|^\s*\^\|^$" | cut -c1-300; }
m addTrims '{"ranges":[{"startSec":0,"endSec":1},{"startSec":5,"endSec":11},{"startSec":18.5,"endSec":19.7}]}'
m addZoom '{"startSec":2,"endSec":4.5,"customScale":1.8,"focusMode":"auto"}'
m addZoom '{"startSec":12,"endSec":17.5,"customScale":1.6,"focusMode":"auto"}'
m setEditorSettings '{"padding":12,"backgroundBlur":1,"shadowIntensity":0.6,"borderRadius":32,"motionBlurAmount":0.35,"cursor":{"show":true,"size":1.5,"smoothing":0.5,"motionBlur":0.5,"clickBounce":0}}'
