"""Tile a .cursor.json to one hour: copies of the samples shifted by the take's length."""
import json, sys
src, dst = sys.argv[1], sys.argv[2]
d = json.load(open(src))
s = d["samples"]; span = s[-1]["timeMs"] + 50
out = []
k = 0
while k * span < 3600_000:
    out += [dict(x, timeMs=x["timeMs"] + k * span) for x in s]
    k += 1
d["samples"] = out
json.dump(d, open(dst, "w"))
print(len(out), "samples,", out[-1]["timeMs"] / 1000, "s")
