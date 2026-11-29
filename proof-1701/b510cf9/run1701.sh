#!/bin/bash
# Starts a private X display and runs the PR build's MCP server on stdio.
D=:83
W=$HOME/rusuban/openscreen/worker-20261129121329-fb36/e2e
mkdir -p $W
if ! pgrep -f "Xvfb $D" >/dev/null; then
  /nix/store/bkvwkiz210ad06knwbfmpfhvsv6s7hi3-xvfb-21.1.24/bin/Xvfb $D -screen 0 1920x1080x24 >$W/xvfb.log 2>&1 &
  sleep 2
fi
export DISPLAY=$D XDG_SESSION_TYPE=x11
unset WAYLAND_DISPLAY
(sleep 4; DISPLAY=$D ffplay -loglevel error -f lavfi -i testsrc2=size=1600x900:rate=30 -t 60 -left 100 -top 80 -noborder >/dev/null 2>&1) &
exec dbus-run-session -- $HOME/rusuban/openscreen/os-1701.AppImage --appimage-extract-and-run mcp 2>$W/mcp.err
