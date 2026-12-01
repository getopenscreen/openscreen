#!/bin/bash
# macOS series: interleaved base/head exports and live-preview sessions through the addon.
P=$(cd "$(dirname "$0")/.." && pwd); . $P/env.sh; cd $P; mkdir -p out
FF=$W/crates/thirdparty/ffmpeg-n8.1.2-macos64-lgpl-shared/bin/ffmpeg
addon() { [ $1 = base ] && echo $W/electron/native/compositor-view/build/compositor_view.node || echo $W/.proof-head/electron/native/compositor-view/build/compositor_view.node; }
exp() { printf "%s\t%s\t%s\n" $3 $1 "$(node tools/mac-run.mjs $(addon $1) dump-$1/$2.json export out/$3-$1.mp4 2>/dev/null | tail -1)" | tee -a out/exports.tsv; }
prev() { # ver project tag play
	local r=$(node tools/mac-run.mjs $(addon $1) dump-$1/$2.json preview out/$3-$1 960 540 2,7 $4 2>/dev/null | tail -1)
	printf "%s\t%s\t%s\n" $3 $1 "$r" | tee -a out/preview.tsv
	for t in 2 7; do [ -f out/$3-$1.preview-${t}s.rgba ] && $FF -v error -y -f rawvideo -pix_fmt rgba -s 960x540 -i out/$3-$1.preview-${t}s.rgba out/$3-$1.preview-${t}s.png && rm out/$3-$1.preview-${t}s.rgba; done
}
for r in 0 1 2 3 4 5; do
	if [ $((r % 2)) = 0 ]; then o="base head"; else o="head base"; fi
	for v in $o; do exp $v ref-noshadow noshadow-r$r; done
done
for v in base head; do exp $v ref-legacy03 legacy03; done
for p in none close soft lifted floating ambient; do exp head preset-$p preset-$p; done
for r in 0 1 2 3; do
	if [ $((r % 2)) = 0 ]; then o="base head"; else o="head base"; fi
	for v in $o; do prev $v ref-noshadow pnoshadow-r$r 10; done
done
for v in base head; do prev $v ref-legacy03 plegacy03 0; done
for p in none close soft lifted floating ambient; do prev head preset-$p ppreset-$p 0; done
echo ALL_DONE | tee -a out/exports.tsv
