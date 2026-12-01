#!/bin/bash
# cmp-export.sh <base.mp4> <head.mp4>: bitstream hash, decoded per-frame md5 diff, PSNR.
FF=${FF:-ffmpeg}
b=$1; h=$2
echo "sha256 base $(sha256sum "$b" 2>/dev/null | cut -c1-16 || shasum -a 256 "$b" | cut -c1-16)  head $(sha256sum "$h" 2>/dev/null | cut -c1-16 || shasum -a 256 "$h" | cut -c1-16)"
$FF -v error -i "$b" -map 0:v -f framemd5 - | grep -v '^#' | awk -F, '{print $NF}' > /tmp/fb.$$
$FF -v error -i "$h" -map 0:v -f framemd5 - | grep -v '^#' | awk -F, '{print $NF}' > /tmp/fh.$$
nb=$(wc -l < /tmp/fb.$$); nh=$(wc -l < /tmp/fh.$$)
same=$(paste /tmp/fb.$$ /tmp/fh.$$ | awk '$1==$2' | wc -l)
echo "frames base=$nb head=$nh identical=$same"
rm -f /tmp/fb.$$ /tmp/fh.$$
