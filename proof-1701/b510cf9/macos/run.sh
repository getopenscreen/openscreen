#!/bin/zsh
T=/tmp/rusuban-e2e.6LHq; A=$T/app1701/Openscreen.app; cd $T; mkdir -p out
qlmanage -p $T/rusuban-pattern.gif > $T/ql.log 2>&1 &
echo $! > $T/ql.pid
sleep 3
rm -f in outp; mkfifo in outp
open -n -a $A --stdin $T/in --stdout $T/outp --stderr $T/mcp.err --env DO_NOT_TRACK=1 --env OPENSCREEN_DIAGNOSTIC=1 --args --user-data-dir=$T/ud mcp
ELECTRON_RUN_AS_NODE=1 $A/Contents/MacOS/Openscreen $T/mcpf.mjs $T/calls.json $T/in $T/outp > $T/client.log 2>&1
echo "client rc=$?" >> $T/client.log
