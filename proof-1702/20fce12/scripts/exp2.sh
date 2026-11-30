#!/bin/bash
# exp2.sh <build> <scene.sh> <credit on|off> <tag> : fresh app and scene, in-app export at 30 fps, timed
cd ~/rusuban/openscreen/worker-20261130184055-420b/proof
./open.sh "$1" "$2"
c=$(./credit.sh "$3")
echo "$(./exp.sh "$4") $c"
