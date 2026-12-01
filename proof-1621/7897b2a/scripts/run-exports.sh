#!/bin/bash
# Interleaved base/head CLI exports of the proof projects; one line per run in out/exports.tsv.
P=$(cd "$(dirname "$0")/.." && pwd); cd $P; . ./env.sh
exp() { # ver project tag
	local o=out/$3-$1.mp4 t0 t1
	rm -f $o; t0=$(date +%s.%N)
	$P/result-$1/bin/openscreen --no-sandbox --ozone-platform=wayland --user-data-dir=$P/profiles/export-$1 export projects/$2.openscreen -o $o --json > out/$3-$1.log 2>&1
	t1=$(date +%s.%N)
	printf "%s\t%s\t%s\t%.2f\t%s\n" $3 $1 $2 $(echo "$t1 - $t0" | bc) "$(grep -o '"success":[a-z]*' out/$3-$1.log | tail -1)" | tee -a out/exports.tsv
}
for r in 0 1 2 3; do
	if [ $((r % 2)) = 0 ]; then o="base head"; else o="head base"; fi
	for v in $o; do exp $v ref-noshadow noshadow-r$r; done
done
for v in base head; do exp $v ref-legacy03 legacy03; done
for p in none close soft lifted floating ambient; do exp head preset-$p preset-$p; done
echo ALL_DONE >> out/exports.tsv
