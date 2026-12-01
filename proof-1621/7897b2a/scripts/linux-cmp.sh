#!/bin/bash
# Linux comparisons once exports and GUI sessions are done. Writes out/cmp.txt and the grids.
P=$(cd "$(dirname "$0")/.." && pwd); cd $P/out
T=../tools; C=cmp.txt; : > $C
for x in noshadow legacy03; do echo "== export $x base vs head" >> $C; bash $T/cmp-export.sh $x-base.mp4 $x-head.mp4 >> $C; done
echo "== export soft (head) vs noshadow (head)" >> $C; bash $T/cmp-export.sh noshadow-head.mp4 preset-soft-head.mp4 | tail -1 >> $C
for p in none close lifted floating ambient; do echo "== export soft vs $p (head): $(bash $T/cmp-export.sh preset-soft-head.mp4 preset-$p-head.mp4 | tail -1)" >> $C; done
for x in noshadow-r0 noshadow-r1 noshadow-r2 legacy03; do for t in 2 7; do
	a=$(md5sum < gui/$x-base.preview-${t}s.png); b=$(md5sum < gui/$x-head.preview-${t}s.png)
	echo "preview $x t=$t base vs head: $([ "$a" = "$b" ] && echo identical || echo DIFFERENT)" >> $C
done; done
mkdir -p g
for p in none close soft lifted floating ambient; do for t in 2 7; do
	ffmpeg -v error -y -i gui/preset-$p-head.preview-${t}s.png -vf scale=960:540:flags=area g/p-$p.preview-${t}s.png
	echo "preset-$p t=$t preview vs export $(bash $T/cmp-preview.sh preset-$p-head.mp4 gui/preset-$p-head.preview-${t}s.png $t 60 g/cmp-$p)" >> $C
done; done
for t in 2 7; do echo "base noshadow t=$t preview vs export $(bash $T/cmp-preview.sh noshadow-base.mp4 gui/noshadow-r0-base.preview-${t}s.png $t 60 g/cmpbase-noshadow)" >> $C; done
for t in 2 7; do bash $T/grid.sh ffmpeg g/cmp- g/p- "" $t presets-camera-${t}s.png; done
echo CMP_DONE >> $C
