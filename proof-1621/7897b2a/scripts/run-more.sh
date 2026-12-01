#!/bin/bash
# Extra clean export rounds (load average logged), then the GUI series.
P=$(cd "$(dirname "$0")/.." && pwd); cd $P; . ./env.sh
until grep -q ALL_DONE out/exports.tsv; do sleep 5; done
exp() {
	local o=out/$3-$1.mp4 t0 t1 la
	rm -f $o; la=$(cut -d" " -f1 /proc/loadavg); t0=$(date +%s.%N)
	$P/result-$1/bin/openscreen --no-sandbox --ozone-platform=wayland --user-data-dir=$P/profiles/export-$1 export projects/$2.openscreen -o $o --json > out/$3-$1.log 2>&1
	t1=$(date +%s.%N)
	printf "%s\t%s\t%s\t%.2f\t%s\tload=%s\n" $3 $1 $2 $(echo "$t1 - $t0" | bc) "$(grep -o '"success":[a-z]*' out/$3-$1.log | tail -1)" $la | tee -a out/exports2.tsv
}
for r in 4 5 6 7; do
	if [ $((r % 2)) = 0 ]; then o="base head"; else o="head base"; fi
	for v in $o; do exp $v ref-noshadow noshadow-r$r; done
done
echo ALL_DONE >> out/exports2.tsv
bash tools/run-gui.sh
