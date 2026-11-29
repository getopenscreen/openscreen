#!/bin/bash
# c.sh <script.mjs> args : node against the app's CDP port 9385
cd "$(dirname "$0")"; CDP_PORT=9385 exec ./nodejs/bin/node "$@"
