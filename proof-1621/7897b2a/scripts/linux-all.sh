#!/bin/bash
# Linux series after the re-lease: setup, pixel exports, then real-app GUI sessions (Xvfb :86).
P=$(cd "$(dirname "$0")/.." && pwd); cd $P
ln -sfn /nix/store/qxr1g501bzjz4j78s2pg7c5lbhna2wl4-openscreen-2.4.0 result-base
ln -sfn /nix/store/8mk83flf47y7ia5xyvma4a4fys3d8qm1-openscreen-2.4.0 result-head
printf '#!/bin/bash\nexec nix --extra-experimental-features "nix-command flakes" shell nixpkgs#nodejs_22 -c node "$@"\n' > node.sh; chmod +x node.sh
cat > envx.sh <<"X"
export XDG_RUNTIME_DIR=/run/user/$(id -u) DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus
export VK_DRIVER_FILES=/nix/store/v5c40hysv678q0yjwvdi0q97rdmxr9r4-mesa-26.2.1/share/vulkan/icd.d/lvp_icd.x86_64.json
export VK_ICD_FILENAMES=$VK_DRIVER_FILES
export DISPLAY=:86 XDG_SESSION_TYPE=x11 OZONE=x11; unset WAYLAND_DISPLAY
X
. ./envx.sh
mkdir -p out/gui
./node.sh tools/gen-projects.mjs media gen > /dev/null && ./node.sh tools/variants.mjs gen projects
exp() {
	local o=out/$3-$1.mp4 t0 t1 la
	rm -f $o; la=$(cut -d" " -f1 /proc/loadavg); t0=$(date +%s.%N)
	$P/result-$1/bin/openscreen --no-sandbox --ozone-platform=x11 --user-data-dir=$P/profiles/export-$1 export projects/$2.openscreen -o $o --json > out/$3-$1.log 2>&1
	t1=$(date +%s.%N)
	printf "%s\t%s\t%s\t%.2f\t%s\tload=%s\n" $3 $1 $2 $(echo "$t1 - $t0" | bc) "$(grep -o '"success":[a-z]*' out/$3-$1.log | tail -1)" $la | tee -a out/exports3.tsv
}
for v in base head; do exp $v ref-noshadow noshadow; exp $v ref-legacy03 legacy03; done
for p in none close soft lifted floating ambient; do exp head preset-$p preset-$p; done
echo EXPORTS_DONE >> out/exports3.tsv
bash tools/run-gui.sh
