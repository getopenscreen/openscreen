#!/bin/bash
# restart.sh <worktree>: stops the app on CDP 9385, starts the build in <worktree> on a private profile
cd ~/rusuban/openscreen/worker-20261130184055-420b/proof
for p in $(pgrep -f "remote-debugging-port=9385"); do kill $p; done; sleep 3
rm -rf ud
mkdir -p ud; printf '{"enabled":true,"port":47821,"allowEdits":true}' > ud/mcp-server.json
setsid nohup ./app.sh "$1" > "app-$(basename "$1").log" 2>&1 < /dev/null & disown
