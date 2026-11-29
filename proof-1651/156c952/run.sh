#!/bin/bash
# Proof runs for #1651. Usage: run.sh (from the work folder).
set -u
export PATH="$(pwd)/head/crates/thirdparty/ffmpeg-n8.1.2-win64-lgpl-shared/bin:$PATH"
W=$(pwd -W 2>/dev/null || pwd)
SRC="$W/media/rec.mp4"
bin() { ls -t target-$1/release/deps/proof_1651-*.exe | head -1; }
run() { # side out scene smooth heavy focus keep exports
  mkdir -p out/$2
  PROOF_SOURCE="$SRC" PROOF_OUT="$W/out/$2" PROOF_SCENE=$3 PROOF_SMOOTH=$4 PROOF_HEAVY=$5 PROOF_FOCUS=$6 PROOF_KEEP=$7 PROOF_EXPORTS=$8 \
    "$(bin $1)" --nocapture --test-threads=1 > out/$2.log 2>&1
  echo "$2 exit $?"
}
for s in base head; do
  run $s $s-single single 0.5 0 auto 0-0 0
  run $s $s-cut cut 0.5 0 auto 0-0 0
  run $s $s-heavy cut 0.5 1 auto 100-340 0
  run $s $s-heavyman cut 0.5 1 manual 0-0 0
  run $s $s-single-mp4 single 0.5 0 auto 0-0 1
done
run head raw-cut cut 0 0 auto 0-0 0
run head raw-heavy cut 0 1 auto 100-340 0
for r in 1 2 3; do for s in base head; do
  run $s t-$s-heavy-$r cut 0.5 1 auto 0-0 3; cp out/t-$s-heavy-$r/export_times.txt out/t-$s-heavy-$r.times
  run $s t-$s-light-$r single 0.5 0 auto 0-0 3; cp out/t-$s-light-$r/export_times.txt out/t-$s-light-$r.times
  rm -f out/t-$s-*-$r/export0.mp4
done; done
echo done
# Per-cut cost on a 1-hour track (PROOF_LONG = media/hour.mp4, its .cursor.json tiled by tile.py).
PROOF_LONG="$W/media/hour.mp4" "$(ls -t target-head/release/deps/openscreen_compositor-*.exe | head -1)" proof_cache --nocapture --test-threads=1 > out/cache.log 2>&1; echo cache $?
PROOF_LONG="$W/media/hour.mp4" "$(ls -t target-base/release/deps/proof_base_cost-*.exe | head -1)" --nocapture > out/base-cost.log 2>&1; echo base-cost $?
run base raw-heavy-base cut 0 1 auto 100-340 0
for s in base head; do
  PROOF_SOURCE="$SRC" PROOF_SIDE=$s "$(ls -t target-head/release/deps/proof_follow-*.exe | head -1)" --nocapture > out/follow-$s.log 2>&1; echo follow-$s $?
done
echo all-done
