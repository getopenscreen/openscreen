#!/bin/bash
# setup2.sh : the heavy scene with a sped-up end: trims 0-1 and 5-11 s, the same zooms and effects, 15-20 s at 2x
cd ~/rusuban/openscreen/worker-20261130184055-420b/proof
m() { ./c.sh mcps.mjs "$@" 2>&1 | grep -v -i "warning\|await\|^\s*\^\|^$" | cut -c1-300; }
m addTrims '{"ranges":[{"startSec":0,"endSec":1},{"startSec":5,"endSec":11}]}'
m addZoom '{"startSec":2,"endSec":4.5,"customScale":1.8,"focusMode":"auto"}'
m addZoom '{"startSec":12,"endSec":17.5,"customScale":1.6,"focusMode":"auto"}'
m addSpeed '{"startSec":15,"endSec":20,"speed":2}'
m setEditorSettings '{"padding":12,"backgroundBlur":1,"shadowIntensity":0.6,"borderRadius":32,"motionBlurAmount":0.35,"cursor":{"show":true,"size":1.5,"smoothing":0.5,"motionBlur":0.5,"clickBounce":0}}'
