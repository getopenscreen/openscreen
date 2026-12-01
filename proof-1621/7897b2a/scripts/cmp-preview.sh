#!/bin/bash
# cmp-preview.sh <export.mp4> <preview.png> <t> <fps> <outprefix>: export frame at t, scaled to the
# preview's size; writes side-by-side and reports PSNR/SSIM (same picture, not pixel-exact expected).
FF=${FF:-ffmpeg}
e=$1; p=$2; t=$3; fps=$4; o=$5
n=$(awk "BEGIN{printf \"%d\", $t*$fps + 0.5}")
$FF -v error -y -i "$e" -vf "select=eq(n\,$n)" -frames:v 1 "$o.export-${t}s.png"
$FF -v error -y -i "$o.export-${t}s.png" -i "$p" -filter_complex "[0:v][1:v]scale2ref=flags=area[e][p];[e]format=rgb24[e2];[p]format=rgb24[p2];[e2][p2]hstack" "$o.side-${t}s.png"
$FF -v info -i "$o.export-${t}s.png" -i "$p" -filter_complex "[0:v][1:v]scale2ref=flags=area[e][p];[e]format=yuv444p[e2];[p]format=yuv444p[p2];[e2][p2]ssim" -f null - 2>&1 | grep -o "All:[0-9.]*" | sed "s/^/ssim /"
