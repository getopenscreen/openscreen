# OpenScreen 2.4.0-rc.1 microphone TCC abort

The mac-legacy-crash-repeat worker inspected a Problem Report identifying the main OpenScreen executable, SIGABRT under TCC, and NSMicrophoneUsageDescription. A legacy window capture repeat with microphone, system audio and webcam off succeeded, including Studio playback and opening the exported MP4. The mac-tcc-diagnose worker verified that the installed signed arm64 bundle contains NSMicrophoneUsageDescription and has main executable UUID 4C4C44BB-5555-3144-A1A3-D002518B92EF.

The dedicated M1 Mac ran macOS 27.0.1 (26A434). This run acquired and released its lease. The console had an interactive user, but this run exposed no desktop computer-use tool and the Rusuban shell hook denied the machine diagnostic. The previous run was denied SSH access to the report directory and unified logs. Crash UUID comparison, triggered thread and TCC attribution remain pending. The release tag points to e88b6956. The installed binary's source commit remains unverified. This run made no new recording and changed no settings or privacy grants.

The crash is tracked separately in [#1761](https://github.com/getopenscreen/openscreen/issues/1761).
