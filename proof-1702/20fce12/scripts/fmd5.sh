#!/bin/bash
# fmd5.sh <a.mp4> <b.mp4> : decoded-frame md5 of both (in out/); frame count, differing frames and their time span at 30 fps
cd ~/rusuban/openscreen/worker-20261130184055-420b/proof/out
for f in "$1" "$2"; do [ -f "${f%.mp4}.md5" ] || ffmpeg -v error -i "$f" -map 0:v -f framemd5 "${f%.mp4}.md5"; done
paste -d"|" <(grep -v "^#" "${1%.mp4}.md5" | awk -F, '{print $NF}') <(grep -v "^#" "${2%.mp4}.md5" | awk -F, '{print $NF}') | awk -F"|" -v A="$1" -v B="$2" '
 { n++; if ($1!=$2) { d++; if (!s) { f=n-1; s=1 } l=n-1 } }
 END { printf "%s vs %s: frames=%d differ=%d", A, B, n, d; if (d) printf " first=%d (%.3fs) last=%d (%.3fs)", f, f/30, l, l/30; print "" }'
