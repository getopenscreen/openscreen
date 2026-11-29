#!/bin/bash
# Windows: a test-pattern window in the console session, then the PR build's MCP server on stdio.
W=/g/rusuban-work/worker-20261129221826-4f7b
cd $W/win
ffplay -loglevel error -f lavfi -i testsrc2=size=1280x720:rate=30 -t 45 -window_title rusuban-pattern -left 100 -top 80 >/dev/null 2>&1 &
sleep 4
DO_NOT_TRACK=1 OPENSCREEN_DIAGNOSTIC=1 node $W/mcpc.mjs calls.json $W/win-art/app/Openscreen.exe --user-data-dir=$W/win/ud mcp > client.log 2>mcp.err
echo "client rc=$?" >> client.log
wait
