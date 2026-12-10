# macOS recording recovery QA follow-up

The mac lease provided SSH as `rusuban` on arm64 macOS 27.0.1 (26A434).
The interactive console belonged to `m1`. PID 27223 was running under `m1`
from the expected signed 2.5.0-rc.1 QA app path. The baseline was identified
by the previous run as `ebc029412d70660b243d508c120524b56a1ee88d`.

The leased account received Permission denied for
`/Users/m1/qa-openscreen-mic-ab.uzZz4S/candidate` and could not read the app
bundle. The earlier report of two six-second HUD takes, zero-duration Studio
media and no export save panel could not be corroborated against the two
original assets or logs. Whether the files were written and decodable,
where the handoff failed, and whether the stale helper failure reported
in #1765 occurred are undetermined.

The leased account had no interactive GUI session and this run had no
computer-use tool for the Mac. The two-take playback and export comparison
with draft #1766 at `f6c0218d4b13b97dd4880bb93daf3cc3e5f13ac3` was skipped.
The earlier screen/system-audio and tone-helper microphone prompts were
reported unanswered. This run made no changes to consent or the originals.
Evidence remains pending and the lease was released.
