# macOS legacy Launch Services QA follow-up

Refs #1761. This is a partial diagnosis, not release promotion QA.

## Published artifact

The GitHub release tag `v2.4.0-rc.1` resolves to `e88b6956df922a58dcccc5427560c42313d9f242`. The downloaded `Openscreen-Mac-arm64-2.4.0-rc.1.zip` matched the published SHA-256. The extracted Mach-O UUID `4C4C44BB-5555-3144-A1A3-D002518B92EF` matches the installed UUID reported in #1761. The ASAR hash matches the prior worker's installed bundle. Together these identify the published build's main executable identity and application payload. They do not establish which binary generated the crash.

| File | SHA-256 |
| --- | --- |
| arm64 release ZIP | `1b31f9893792c75816829823b50413b07a3a2f9c070cf075f09e5da6876bfbfc` |
| Bundle main executable | `92ac27ac6652d4d4340ae7dbA15af8be50ceeb70d744f07c0d80986eedec7b22` |
| `app.asar` | `cbcdf96abaa640a7a01a2c6b35311f1aa0f830e4bb42104908c2544194575b9e` |
| Main `Info.plist` | `55d5352b95630023e32a752774a286b0701da1c0f806d06698ee399aa814b8fc` |

The published plist declares `com.etiennelescot.openscreen`, short and build versions `2.4.0-rc.1`, minimum macOS 13.0, and `NSMicrophoneUsageDescription` with the value “OpenScreen needs microphone access to record voice audio.” The prior worker reported Developer ID team `M4LK7C6S84` on the installed bundle.

## Dedicated Mac check

Rusuban granted the Mac lease. SSH confirmed macOS 27.0.1 (26A434), console user `m1`, and SSH user `rusuban` (UID 503). Strict deep signature verification of `/Applications/Openscreen.app` succeeded. The installed executable, ASAR, and plist matched all three extracted ZIP hashes. The Developer ID application team was `M4LK7C6S84`, with CDHash `d3289217a2ee4a7000a99d34bbf86226b1b86db4`.

This worker had no approved computer-use tool exposed for the leased session. The SSH identity could neither inspect GUI domain 501 nor access the GUI account's private staging folder. No authorized GUI-writable output destination was exercised. The microphone take, Studio export, MP4 frame and AAC decoding, timing measurements, and Finder versus direct binary comparison remain pending. The prior 8-second Studio playback is separate evidence from the prior worker.

macOS denied access to the system and GUI account DiagnosticReports directories and to the local unified log store. The crash image UUID, triggered thread and TCC requesting and responsible process attribution remain unverified. The observed pilot PID 39514 and staged fixture PID 59616 were left running. No app, prompt, permission or TCC setting was changed. The Mac lease was released.
