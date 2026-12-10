# Finder microphone check for #1761

Dedicated Mac mini M1, macOS 27.0.1 (26A434), 1920 × 1080 enrolled m1 console. The QA driver verified screen capture, input, and Accessibility. SSH used the separate rusuban account. Physical mic, other displays and older macOS were outside this check.

## Signed 2.4.0-rc.1

The installed arm64 bundle passed strict deep signature verification. Executable UUID was 4C4C44BB-5555-3144-A1A3-D002518B92EF. The [previous report](https://github.com/getopenscreen/openscreen/blob/471e8dd5/mac-1761-followup.md) ties the signed bundle to e88b6956df922a58dcccc5427560c42313d9f242.

1. Opened /Applications/Openscreen.app from Finder at 01:58:56 local time. SSH confirmed newly started PID 15303, parent PID 1, with no command-line arguments. A separate older CLI process and the staged 2.5.0-rc.1 Studio were already present.
2. Used the HUD with the preselected synthetic OpenScreen QA Legacy window, microphone enabled, system audio and webcam off. Started the take, observed the running timer, stopped, and saw the expected synthetic window in Studio. No abort occurred on this take.
3. Exported MP4 at 1686 × 1080 and 60 fps to the m1 account's Downloads, reusing the writable destination verified by [#1759 QA](https://github.com/getopenscreen/openscreen/blob/76b2fbe0/technical-documentation/testing/macos-2.5.0-rc.1-qa.md#continuation). Copied via Finder to the leased worktree for inspection. FFmpeg decoded the export through completion. H.264 had 301 frames and lasted 5.016667 s. AAC had 237 frames and lasted 5.016000 s. Both streams began at 0.000000 s. Mean and peak audio were at the analyzer floor, −91.0 dB. SHA-256 was 06e28b5e290c57ee2b624ec261588751e01695992f930f0f0639fb7d9e133e8d.

The earlier direct-launch crash report named DesktopQA as parent and responsible process with TCC SIGABRT. The Finder process survived the microphone take and export. The SSH account could not open the unified log store or read the copied crash report, so independent TCC log attribution and the crash image UUID comparison remain pending. The separate BlackHole tone utility still had a microphone consent prompt. No already-authorized signal source was verified. The permission prompts and security settings were left untouched. The AAC track confirms stream presence and timing only.

## Current main and #1759

GitHub main was 85da807c4480f4f24148d54d40e5653cfdad67e8. The exact-head CI run 48441811150 exposed no app artifact. Diagnostic run 48441811277 exposed helper bundles. The staged 2.5.0-rc.1 release candidate from #1759 is ebc029412d70660b243d508c120524b56a1ee88d, with a different QA profile. Its export destination and audio observations inform this check. Exact-main Finder capture remains pending. No scoped app defect was isolated for a fix or PR.
