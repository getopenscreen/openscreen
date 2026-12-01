#!/bin/bash
# grid.sh <ff> <exportPrefix> <previewPrefix> <previewSuffix> <t> <out>: per preset, export crop | preview crop (×2).
FF=$1; E=$2; PV=$3; PS=$4; t=$5; out=$6
in=""; fc=""; i=0
for p in none close soft lifted floating ambient; do
	in="$in -i ${E}$p.export-${t}s.png -i ${PV}$p${PS}.preview-${t}s.png"
	fc="${fc}[${i}:v]crop=360:340:1560:740[e${i}];[$((i+1)):v]crop=180:170:780:370,scale=360:340:flags=neighbor[p${i}];[e${i}][p${i}]hstack[r${i}];"
	i=$((i+2))
done
$FF -v error -y $in -filter_complex "${fc}[r0][r2][r4]hstack=3[a];[r6][r8][r10]hstack=3[b];[a][b]vstack" "$out"
