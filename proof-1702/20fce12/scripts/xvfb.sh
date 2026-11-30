#!/bin/bash
# xvfb.sh : display :85 at 1920x1080 for the app
pgrep -f "Xvfb :85" >/dev/null || (setsid nohup $(dirname "$0")/xvfb/bin/Xvfb :85 -screen 0 1920x1080x24 >/dev/null 2>&1 < /dev/null &)
