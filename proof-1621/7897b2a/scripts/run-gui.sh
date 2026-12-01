#!/bin/bash
# Linux real-app series: editor sessions under headless sway, base/head interleaved.
P=$(cd "$(dirname "$0")/.." && pwd); cd $P; . ./envx.sh; mkdir -p out/gui; rm -f out/gui.tsv
g() { # ver project tag seek play
	./node.sh tools/gui.mjs --app $P/result-$1-nosandbox.sh --profile $P/profiles/gui-$1 --project projects/$2.openscreen --out out/gui/$3-$1 --seek $4 --play $5 | tail -1 | cut -c1-400 | sed "s/^/$3 $1 /" | tee -a out/gui.tsv
	sleep 3
}
for v in base head; do [ -x $P/result-$v-nosandbox.sh ] || printf '#!/bin/bash\nexec %s --no-sandbox "$@"\n' $P/result-$v/bin/openscreen > $P/result-$v-nosandbox.sh; chmod +x $P/result-$v-nosandbox.sh; done
for r in 0 1 2; do
	if [ $((r % 2)) = 0 ]; then o="base head"; else o="head base"; fi
	for v in $o; do g $v ref-noshadow noshadow-r$r 2,7 20; done
done
for v in base head; do g $v ref-legacy03 legacy03 2,7 0; done
for p in none close soft lifted floating ambient; do g head preset-$p preset-$p 2,7 0; done
echo ALL_DONE >> out/gui.tsv
