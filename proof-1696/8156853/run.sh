#!/bin/bash
# Proof runs for #1696 on Windows (from the work folder). base/ = main 5349148c, head = PR worktree.
set -u
export PATH="$(pwd)/head-ffmpeg:$PATH"
W=$(pwd -W 2>/dev/null || pwd)
SRC="$W/src/rec.mp4"
bin() { if [ $1 = base ]; then ls -t base/crates/target/release/deps/proof_1696-*.exe | head -1; else ls -t /c/Users/etien/.rusuban/worktrees/openscreen/worker-20261129201353-9064/crates/target/release/deps/proof_1696-*.exe | head -1; fi; }
run() { # side out scene smooth heavy focus keep exports
  mkdir -p out/$2
  PROOF_SOURCE="$SRC" PROOF_OUT="$W/out/$2" PROOF_SCENE=$3 PROOF_SMOOTH=$4 PROOF_HEAVY=$5 PROOF_FOCUS=$6 PROOF_KEEP=$7 PROOF_EXPORTS=$8 \
    "$(bin $1)" --nocapture --test-threads=1 > out/$2.log 2>&1
  echo "$2 exit $?"
}
for s in base head; do
  run $s $s-single single 0.5 0 auto 0-0 0
  run $s $s-cut cut 0.5 0 auto 0-0 0
  run $s $s-heavy cut 0.5 1 auto 0-0 0
  run $s $s-single-mp4 single 0.5 0 auto 0-0 1
  run $s $s-heavy-mp4 cut 0.5 1 auto 0-0 1
done
for r in 1 2 3; do for s in base head; do
  run $s t-$s-heavy-$r cut 0.5 1 auto 0-0 3; cp out/t-$s-heavy-$r/export_times.txt out/t-$s-heavy-$r.times
  run $s t-$s-light-$r single 0.5 0 auto 0-0 3; cp out/t-$s-light-$r/export_times.txt out/t-$s-light-$r.times
  rm -f out/t-$s-*-$r/export0.mp4
done; done
echo all-done
