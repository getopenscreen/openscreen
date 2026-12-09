# PR #1728 Linux GPU review

Base: 7949d409335c207508ea3abea48cd03183f4a9b3
Head: 3d4339d4cec1ba4cb96cd3f12d40c1edf5e3d171

Reviewed the four changed files. The timeline walker distinguishes an interior camera gap from a truncated camera track. Linux retains the first later frame as decoder lookahead when the timestamp gap exceeds 0.5 seconds. The Linux decoder also uses this path during EOF drain, so the real-app seek comparison should cover a first returning frame emitted during drain, as well as a gap midstream. Check hold and resume timing at the cut, after seeking into the gap, and across the first returning frame. The added native tests cover export at an interior gap and rejection after a truncated track. I did not run them. The exact head showed CodeRabbit success as its only check.

## Desktop evidence pending

Vivobook (Linux) was leased, reached via SSH and released. The authorized rusuban account had no interactive graphical session and could not read or write /dev/dri/renderD128. The desktop session belonged to a different account. The required computer-use MCP was unavailable in this run.

Both builds remain untested in the real app. Skipped checks include base reproduction and head validation at cut and seek, unaffected reference export pixel identity, matched preview/export composition and timing, and before-and-after heavy-case export time, preview FPS, frame time, seek latency, CPU/GPU usage and dropped frames. Shared behavior also needs macOS and Windows parity before merge. Rusuban evidence is pending on the requested head.
