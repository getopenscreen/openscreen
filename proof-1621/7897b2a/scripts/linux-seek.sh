#!/bin/bash
# Preview captures with ruler-click seeks, then preview-vs-export comparisons and grids.
P=$(cd "$(dirname "$0")/.." && pwd); cd $P; . ./envx.sh
g() { ./node.sh tools/gui.mjs --app $P/result-$1-nosandbox.sh --profile $P/profiles/gui-$1 --project projects/$2.openscreen --out out/gui/seek-$2-$1 --seek 2,7 --play 0 | cut -c1-400 | tee -a out/seek.tsv; sleep 2; }
for v in base head; do g $v ref-noshadow; g $v ref-legacy03; done
for p in none close soft lifted floating ambient; do g head preset-$p; done
cd out; C=cmp-seek.txt; : > $C
for x in ref-noshadow ref-legacy03; do for t in 2 7; do
	a=$(md5sum < gui/seek-$x-base.preview-${t}s.png); b=$(md5sum < gui/seek-$x-head.preview-${t}s.png)
	echo "preview $x t=$t base vs head: $([ "$a" = "$b" ] && echo identical || echo DIFFERENT)" >> $C; done; done
for p in none close soft lifted floating ambient; do for t in 2 7; do
	ffmpeg -v error -y -i gui/seek-preset-$p-head.preview-${t}s.png -vf scale=960:540:flags=area g/sp-$p.preview-${t}s.png
	echo "preset-$p t=$t preview vs export $(bash ../tools/cmp-preview.sh preset-$p-head.mp4 gui/seek-preset-$p-head.preview-${t}s.png $t 60 g/scmp-$p)" >> $C
done; done
for t in 2 7; do echo "base noshadow t=$t preview vs export $(bash ../tools/cmp-preview.sh noshadow-base.mp4 gui/seek-ref-noshadow-base.preview-${t}s.png $t 60 g/scmpbase-noshadow)" >> $C; done
for t in 2 7; do bash ../tools/grid.sh ffmpeg g/scmp- g/sp- "" $t presets-camera-seek-${t}s.png; done
echo SEEK_DONE >> $C
