#!/bin/bash
# app.sh <openscreen store path>: runs that build on Xvfb :85, CDP 9385, inspector 9285, private profile ud/, lavapipe
export XDG_RUNTIME_DIR=/run/user/$(id -u) DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus
export VK_ICD_FILENAMES=/nix/store/v5c40hysv678q0yjwvdi0q97rdmxr9r4-mesa-26.2.1/share/vulkan/icd.d/lvp_icd.x86_64.json
export LD_LIBRARY_PATH=/nix/store/lk4614327cn1h9z3m6cvnls95n13m1cj-vulkan-loader-1.4.357.0/lib
export DISPLAY=:85 XDG_SESSION_TYPE=x11 OPENSCREEN_DISABLE_CONTENT_PROTECTION=1; unset WAYLAND_DISPLAY
exec "$1/bin/openscreen" --ozone-platform=x11 --remote-debugging-port=9385 --inspect=9285 --password-store=basic --no-sandbox --user-data-dir=$HOME/rusuban/openscreen/worker-20261130184055-420b/proof/ud
