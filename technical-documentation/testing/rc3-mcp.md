# OpenScreen 3.0.0-rc.1 CLI and MCP results

**18 December 2026.** The [13 offline tests](transcript-v3.md#headless-companion-checks)
passed on the Windows VM, Windows host, Mac and Vivo. The runs below use separate
builds. The first section records the original suite on the frozen candidate. See the
[desktop results](manual-e2e-checklist.md#native-300-release-candidates) for the
remaining device and live provider checks.

## Release retest 79b926b6

The build from `release/v3.0.0` commit `79b926b654b38b2d0efad0e6740ecafb003d6302` ran MCP-01
through MCP-13, including the opt-in local Whisper case. The Windows test harness used
Git tree `1645e35dd9567f7e085bc59225a83e95ec7db7b9` with 217 verified files in `crates`.
The source run passed all 13 cases in 28.36 s. Harness SHA-256
`395fb437dcfb9adb4eaa4fc8e4616f49a180a522799544028151889efdc93e84`.

All the package checks used `OPENSCREEN_MCP_BIN_DIR` and separate test profiles.
The archived binaries and their extracted executables are identified below.

| Platform | Headless result | Package SHA-256 |
|---|---|---|
| Windows host (x64 ZIP) | 13 passed in 16.89 s | `01fb1b9e1ecbba795562446e0d24a18cf24d29f8661971027d4041b3009a09f5` |
| Windows 11 LTSC VM (same ZIP) | 13 passed in 64.53 s | `01fb1b9e1ecbba795562446e0d24a18cf24d29f8661971027d4041b3009a09f5` |
| Apple M1 (macOS DMG) | 13 passed in 7.57 s | `49ebccf5254234d1371b93a904848a806cdaf118ddc5af4a87a090136504fd3d` |
| Linux Vivo (x86_64 tar.gz) | 13 passed in 19.84 s | `fd0e051e59ada27d3ea135c9964d9ca17c7cbc3122c9f20625c1bf59cdaa6d04` |

| Platform | CLI SHA-256 | MCP SHA-256 |
|---|---|---|
| Windows host | `53d0d4ef8aef855c42e23e1a9a567be92d2a4f5d5d1ec0c97e778ca607e57236` | `6f9d2a476b5c35783451a9e7cc67fe3bea59d729109639b50ad9a556f11e8f90` |
| Windows 11 LTSC VM | `53d0d4ef8aef855c42e23e1a9a567be92d2a4f5d5d1ec0c97e778ca607e57236` | `6f9d2a476b5c35783451a9e7cc67fe3bea59d729109639b50ad9a556f11e8f90` |
| Apple M1 | `011c5721e7adebb384f71f3db042ac793e128608a25be0e1b5992f80456e9b6e` | `25fbb379facc32d24b5c749fceb3ce54abe20677bf2eabf3a908de5cf1358fc8` |
| Linux Vivo | `4ab3d10cf5e041fa979fc3e52bd3e7d5c52c2093a86ce1548462e55968058275` | `7b4a15287e031fca5fbe8180eb75654e22d4e9098a105799eb9797d4b48c7b6c` |

| Platform | MCP-03 MP4 SHA-256 | MCP-08 SRT SHA-256 |
|---|---|---|
| Windows host | `72018ff401b230859190b8e2ea81c9260d04a53d0fb66928a529430a42279dfb` | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| Windows 11 LTSC VM | `70661ec357381aa876483a66be368bcee53974ac9b8c429f416fc262f1bd0d45` | `153603d159e6de2659f0be8b7821f3ccb769e1121efbede3a7d29df3ee7cb2ad` |
| Apple M1 | `487d3b71753164ed6a0632a9137ba9ec3011a69c06d02cf5913fd78ac6a2266b` | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| Linux Vivo | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` | `427b7b5c4ee05ca88703fdd3fa53ae6ac6a8bc928382e1241815a826651116e4` |

The VM export metadata file `mcp-export.json` had SHA-256
`55dafd1aa8a966d2ad52be31080c4a8824d08986345aef05236830fc87584302`.

The Windows host used the packaged local Whisper and FFmpeg binaries. The
audio preflight rejected both attempts per executable to transcribe a video without
an audio stream. The next clip with speech yielded 22 timed words despite missing
audio metadata. The 8.3 temporary path and missing-speaker checks also passed.

Editing the middle of a word preserved both word boundaries and the other clip.
Cutting and restoring the terminal duplicate yielded 240, then 480 frames at 24 fps.
Three fills after excluding all words queued no media. Five further fills preserved
the independent per-word choices on both copies.

The real Windows VM fixture in TR3-07 rendered 219 frames in 7.3 s. The maximum
mean error over the 12 held frames against the final source picture was 0.699/255
on a 32 × 24 sample. Each 16× retest produced 72 frames over 3 s, with the expected
24/12/12/24 colour sequence and all four tones.

| Platform and variant | MCP MP4 SHA-256 | CLI MP4 SHA-256 |
|---|---|---|
| Windows host, all | `6b56e8dc7a86b177c3956a24e54228e6086dd6b473fb3094bc9e3c3c93c66ec7` | Same as MCP |
| Linux Vivo, all | `e6a76384374d52814b67e53f93e441e03d1fa425bce1750ad73252838e87a2df` | Same as MCP |
| Apple M1, migrated | `d2375be31a404b76869b2a5885e014e6a3ddbaae85523ed472e6fc4e1306f615` | `b70b39c99440e78a4250c8ed9fa8d61569540ff0ae4fe73662d08d6f57d152eb` |
| Apple M1, canonical only | `24c2c9c3598186a9b51781082f441d51a07785c9709e4ac53b4a0fde19763273` | `807f2fc3a0c89be3c6f9b3ba637cbb4a5da50a6b5dcffc10cd5fb35259bc2bd4` |
| Apple M1, legacy only | `acdcc89fc94e7e78bc3e9d25954f6910cc110d23f6ed17f0943cd1de241776ae` | `eb605ae37a4d3767d940af3f7b1226dbcad2abd72d1fe01e07bcf032e85ab490` |

The 193 targeted Windows source tests from the previous revision passed again.
Four further D3D11 tests reached their assertion markers. A plain seek past the end
left no current image. An explicit hold recovered the last picture and a valid seek
back to the start decoded a fresh frame. The shorter webcam kept its own final frame.
Playback to the end of a multi-clip project stayed on the last clip. This resolved
the stale-frame failure from `5c1f76f5`. The targeted checks overlap with the larger
Windows suite.

**Scope and outstanding checks.** All four installations passed the original 13
offline CLI and MCP cases. The later [MCP-14 and frame checks](#sdk-client-and-independent-decode-checks)
exposed two failures on the frozen build. The additional 16×
exports ran on the Windows host, Mac and Vivo. The 13 cases used local Whisper,
synthetic cached speech and camera media, and refusal checks without provider
credentials. They did not exercise a live paid request, its cancellation, the
quality of fresh lip-sync or physical microphone and camera input. Consult the
desktop reports for device and interface coverage before any release decision.

## Additional test after the cut

The Windows host ran the updated suite against integration
`9ea6300d5c460117bbd7a5e6cbae379fbec76f73`. All 14 stdio tests passed in 24.86 s,
including local Whisper and the real VM freeze at the end of TR3-07.
The 219-frame MP4 measured 7.3 s. The maximum mean error over the 12 held frames
was 0.699 on a scale of 255. MCP-14 verified a whitespace-only draft across both
server entry points. Bulk fill and review kept the queue empty until the draft
contained words. The extracted rc.1 builds were tested with MCP-01 through MCP-13.
The additional test and its fix are outside the frozen packages.

- Synthetic insertion MP4 SHA-256 `47f3ae5ff73fef0474124715c20207276f66df11908ce7bf4d5eb3d8d2ee148f`.
- Local Whisper SRT SHA-256 `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c`.

## Release retest 5c1f76f5

The build from `release/v3.0.0` commit `5c1f76f5c9274ac6bf92e4f1c737b0a5256a0bec` ran MCP-01
through MCP-13, including the opt-in local Whisper case. The Windows test harness used
Git tree `38e8707b399a173d24bf86232232764d474c43e0` with 217 verified files in `crates`.
The source run passed all 13 cases in 26.72 s. Harness SHA-256
`0c97344fb8fff866188bc404a5808b610479ad7393baf1f36a5037213715e7d3`.

All the package checks used `OPENSCREEN_MCP_BIN_DIR` and separate test profiles.
The archived binaries and their extracted executables are identified below.

| Platform | Headless result | Package SHA-256 |
|---|---|---|
| Windows host (x64 ZIP) | 13 passed in 15.48 s | `9ac92e846de0b76d2701abf6d36855e832966a0c8bb686777f762fc35b9ff8d8` |
| Windows 11 LTSC VM (same ZIP) | 13 passed in 54.29 s | `9ac92e846de0b76d2701abf6d36855e832966a0c8bb686777f762fc35b9ff8d8` |
| Apple M1 (macOS DMG) | 13 passed in 6.97 s | `6b36022aaabafc32c0751f58f5685cb1b5883ff61dd756a481d56bd73323b2f6` |
| Linux Vivo (x86_64 tar.gz) | 13 passed in 21.14 s | `a9f18539c392faa30008341a9a3aabf87fe35453bfd71082c6b8dc99bece4e6e` |

| Platform | CLI SHA-256 | MCP SHA-256 |
|---|---|---|
| Windows host | `b4f1fa6de8acce3fa28b5f15569eb57db24186724f87f64b93643bae7bbd59a2` | `8c9be0e678d70978b65004685bf54aad947560d7655cefc2d82b643ad75f0c61` |
| Windows 11 LTSC VM | `b4f1fa6de8acce3fa28b5f15569eb57db24186724f87f64b93643bae7bbd59a2` | `8c9be0e678d70978b65004685bf54aad947560d7655cefc2d82b643ad75f0c61` |
| Apple M1 | `011c5721e7adebb384f71f3db042ac793e128608a25be0e1b5992f80456e9b6e` | `25fbb379facc32d24b5c749fceb3ce54abe20677bf2eabf3a908de5cf1358fc8` |
| Linux Vivo | `4ab3d10cf5e041fa979fc3e52bd3e7d5c52c2093a86ce1548462e55968058275` | `7b4a15287e031fca5fbe8180eb75654e22d4e9098a105799eb9797d4b48c7b6c` |

| Platform | MCP-03 MP4 SHA-256 | MCP-08 SRT SHA-256 |
|---|---|---|
| Windows host | `72018ff401b230859190b8e2ea81c9260d04a53d0fb66928a529430a42279dfb` | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| Windows 11 LTSC VM | `70661ec357381aa876483a66be368bcee53974ac9b8c429f416fc262f1bd0d45` | `153603d159e6de2659f0be8b7821f3ccb769e1121efbede3a7d29df3ee7cb2ad` |
| Apple M1 | `4ef327a31c56ec81c76f736d141617c232a068291da71ffd77030cac652cd9b2` | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| Linux Vivo | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` | `427b7b5c4ee05ca88703fdd3fa53ae6ac6a8bc928382e1241815a826651116e4` |

For the missing-metadata retest, the Windows host passed the same video-only
input to `transcribeFile` and `transcribeClip` through each executable. All four
calls reported the missing audio stream with no model installed and left the project
unchanged. With the local model available, `transcribeClip` recognized 22 words on
the second clip despite its missing audio metadata. No words appeared on the first
clip. Both original recordings kept their hashes.

The host also passed the 8.3 temporary path, missing speaker and mid-word checks.
After a terminal cut and restore, the exports contained 240 and 480 frames at 24 fps.
The real VM fixture in TR3-07 rendered 219 frames over 7.3 s. Across all 12 held frames
the largest mean error against the last real picture was 0.699/255 on the 32 × 24 sample.

Excluding all three words kept the plan empty for voice, camera and the combined
fill. Five more fills after changing individual words on duplicate clips preserved
the independent voice and camera choices. These calls checked saved narration and
generation plans. The macOS notice requires a separate desktop check.

The Windows host, Mac and Vivo each passed all six 16× exports. Every file had the
expected four tones and 72 frames over 3 s, split into 24 blue, 12 red, 12 green
and 24 yellow frames.

| Platform and variant | MCP MP4 SHA-256 | CLI MP4 SHA-256 |
|---|---|---|
| Windows host, all | `6b56e8dc7a86b177c3956a24e54228e6086dd6b473fb3094bc9e3c3c93c66ec7` | Same as MCP |
| Linux Vivo, all | `e6a76384374d52814b67e53f93e441e03d1fa425bce1750ad73252838e87a2df` | Same as MCP |
| Apple M1, migrated | `a843549c1763ed191bb70f8065bfac0845c34abe1f53b4041cfd8aaa7fcab8e2` | `0b47d666a3955a3fd339fe7395fe1c21f230754369abacc1b451e0d47fcf02df` |
| Apple M1, canonical only | `ca60b5174ee7dc03b8025d119caedd2d17d13fe7415fa4c2ad1a12c19726515b` | `112004a70a823dcdfbff0803c064cee5fcd3737f380942306e8d7b40e28a78ce` |
| Apple M1, legacy only | `25f403a0f143d633f2665c8c19b7234c2cd624764b36f53e1b831f969e323b3c` | `8f3038c3a9f14e11eafb15b9dc792dabaa1d9bce732a3b0a20dac39a284c4d43` |

The 193 targeted source tests passed on Windows. The 53 core, 50 app, three CLI
and four MCP tests overlap with the larger Windows suite. We also ran 77 Windows
narration tests, three cursor tests, two opt-in D3D11 compositor exports and the
new Windows audio check for video-only, audio-only and unclassified recordings.
The last test also covered videos with an audio stream and incomplete metadata.

**Scope and outstanding checks.** All offline CLI and MCP checks above passed.
The separate Windows compositor suite exposed a seek beyond the last frame that
could retain a previous image. That failure remained open on this revision.
The Windows VM ran the 13 automated cases. Extra 16× exports ran on the Windows
host, Mac and Vivo. The desktop reports cover physical devices, playback and visible
feedback. Fresh provider output, live cancellation and the quality of synthesized
lip-sync require separate evidence.

## Release retest aedae1fa

The build from `release/v3.0.0` commit `aedae1fa309a1628f9233fe8e8a49449a4e399ab` ran MCP-01
through MCP-13, including the opt-in local Whisper case. The Windows test harness used
Git tree `408ad86c409f0ca56f7a3ae58c5ae7a0619de52e` with 217 verified files in `crates`.
The source run passed all 13 cases in 27.50 s. Harness SHA-256
`c4a79c7a8d84885b0cb201ef15ccb738936a69ebc5853ad195a7f2517bf2872d`.

All the package checks used `OPENSCREEN_MCP_BIN_DIR` and separate test profiles.
The archived binaries and their extracted executables are identified below.

| Platform | Headless result | Package SHA-256 |
|---|---|---|
| Windows host (x64 ZIP) | 13 passed in 14.39 s | `5821c7438b3898d4cf2bf8a3799aab80e8a2d34de188a0df2672015b8d87e2c0` |
| Windows 11 LTSC VM (same ZIP) | 13 passed in 49.99 s | `5821c7438b3898d4cf2bf8a3799aab80e8a2d34de188a0df2672015b8d87e2c0` |
| Apple M1 (macOS DMG) | 13 passed in 19.79 s | `0ab00b18ca9e180d01f3e8db3aafb105d730e0072f7a6a009c8235e27ae48d5c` |
| Linux Vivo (x86_64 tar.gz) | 13 passed in 17.79 s | `4fd2eb03d6f0d6576945ce7b8aa121595c758c8c634c9eb0e7faea7089e6f46d` |

| Platform | CLI SHA-256 | MCP SHA-256 |
|---|---|---|
| Windows host | `aa164ef2a97d50dc07ce71d4f186aa64ba8a65b1970ec09d41029da64e4bf4dd` | `26bcf46e7c97d4c31ec5cbf8b3ae8d5fdf3ccd8e7950a243151ef400d2cc6fd3` |
| Windows 11 LTSC VM | `aa164ef2a97d50dc07ce71d4f186aa64ba8a65b1970ec09d41029da64e4bf4dd` | `26bcf46e7c97d4c31ec5cbf8b3ae8d5fdf3ccd8e7950a243151ef400d2cc6fd3` |
| Apple M1 | `011c5721e7adebb384f71f3db042ac793e128608a25be0e1b5992f80456e9b6e` | `25fbb379facc32d24b5c749fceb3ce54abe20677bf2eabf3a908de5cf1358fc8` |
| Linux Vivo | `4ab3d10cf5e041fa979fc3e52bd3e7d5c52c2093a86ce1548462e55968058275` | `7b4a15287e031fca5fbe8180eb75654e22d4e9098a105799eb9797d4b48c7b6c` |

| Platform | MCP-03 MP4 SHA-256 | MCP-08 SRT SHA-256 |
|---|---|---|
| Windows host | `72018ff401b230859190b8e2ea81c9260d04a53d0fb66928a529430a42279dfb` | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| Windows 11 LTSC VM | `70661ec357381aa876483a66be368bcee53974ac9b8c429f416fc262f1bd0d45` | `153603d159e6de2659f0be8b7821f3ccb769e1121efbede3a7d29df3ee7cb2ad` |
| Apple M1 | `83b399e5b4a27009fa2858d5714a69f475079c79e4848e7eedf4705d90c33adb` | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| Linux Vivo | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` | `427b7b5c4ee05ca88703fdd3fa53ae6ac6a8bc928382e1241815a826651116e4` |

The Windows host passed the 8.3 temporary path, missing speaker, mid-word correction
and terminal cut checks. Cutting the duplicate yielded 240 frames at 24 fps. Restoring
it yielded 480. The real VM recording used in TR3-07 rendered 219 frames in 7.3 s.
Across the 12 held frames the largest mean error against the last real picture was
0.699/255 on the 32 × 24 sample.

The Windows package also passed three additional fills after excluding every word
in “One two three.” Voice alone, camera alone and both together kept the same text,
timings, exclusions and narration revision. All three reviews returned an empty plan.
Only the saved project timestamp changed. Five more rounds after duplicating the clip
preserved the separate voice and camera choices for the middle word of each copy.
The last review had no work queued.

All six additional 16× exports passed on each of the Windows host, Mac and Vivo.
The migrated, canonical-only and legacy-only variants each produced 72 frames in
3 s with the expected 24/12/12/24 colour sequence and all four tones. The hashes
below identify those outputs. The desktop reports cover the progress indicator,
the media library and the playback clock.

| Platform and variant | MCP MP4 SHA-256 | CLI MP4 SHA-256 |
|---|---|---|
| Windows host, all | `6b56e8dc7a86b177c3956a24e54228e6086dd6b473fb3094bc9e3c3c93c66ec7` | Same as MCP |
| Linux Vivo, all | `e6a76384374d52814b67e53f93e441e03d1fa425bce1750ad73252838e87a2df` | Same as MCP |
| Apple M1, migrated | `f24780384d43bbfb7a9b675fbca19357f7d89de858224e0a88444f772879ebae` | `b375941a676aa1c43922279d7b5566e2c12a3450ea9855a04dacbdb256c1d457` |
| Apple M1, canonical only | `8f079574f6ec371a23a625af0aceaf40874363edfce949058f6e78cb8e62c254` | `fb261d8aa132f7ec62fa4d7c7872dec1e47e489084370b85d0409152a89ab625` |
| Apple M1, legacy only | `2ac6039f9cfaf42a235caff020c7d3955e7962fd1f0691acec7de62c3ef7c94d` | `350edd5162bb15a501ffa6225bff716c02c11303f35d604ed9a05d5a57ef0575` |

In a separate run on this extracted commit, all 192 targeted Windows tests passed.
These overlap with the larger Windows suite and should be counted once.
The 53 core tests included the French and English exclusion messages. We ran 50 app,
three CLI and four MCP tests, plus 77 Windows narration tests, two opt-in D3D11
compositor exports and three Windows cursor tests. Those three checked initial
visibility, click and handle history, and timing across startup, pauses and shutdown.

**Scope and outstanding checks.** No failures remained in the offline CLI or MCP
checks for this build. The Windows VM ran the 13 automated cases. The additional
16× exports ran on the Windows host, Mac and Vivo. The source tests for pointer
timing and wording do not establish how the cursor and messages look in the editor.
Consult the desktop reports for those checks. Fresh provider output, live cancellation
and visual quality of synthesized lip-sync require separate evidence.

## Release retest 43624a26

The build from `release/v3.0.0` commit `43624a262c84ea53df31960fc2587079fddc111b` ran MCP-01
through MCP-13, including the opt-in local Whisper case. The Windows test harness used
Git tree `2f24fbfc019e88be885670bf111fadf84746bbdc` with 217 verified files in `crates`.
The source run passed all 13 cases in 30.21 s. Harness SHA-256
`409ebf6b894cb09ddb4515e9190c288218d3299e81d1a7d9bd1ae2615db23ddd`.

All the package checks used `OPENSCREEN_MCP_BIN_DIR` and separate test profiles.
The archived binaries and their extracted executables are identified below.

| Platform | Headless result | Package SHA-256 |
|---|---|---|
| Windows host (x64 ZIP) | 13 passed in 14.31 s | `4bbb598023c891387a31850c76fe98bc74a8f11179e41e3ea3ac26a7be3d74b6` |
| Windows 11 LTSC VM (same ZIP) | 13 passed in 55.80 s | `4bbb598023c891387a31850c76fe98bc74a8f11179e41e3ea3ac26a7be3d74b6` |
| Apple M1 (macOS DMG) | 13 passed in 17.49 s | `ac57ba95d3870952c77ddd9b72525bcdafd333fe2a1f4efff32c64c4f241d709` |
| Linux Vivo (x86_64 tar.gz) | 13 passed in 17.57 s | `b7e7b37d2fbcb6c865de18726e3a83d7d74bbbd682aa50d4d523a3e5f5bff5df` |

| Platform | CLI SHA-256 | MCP SHA-256 |
|---|---|---|
| Windows host | `b278c81dbc05ee23b2c2ad0b8c627b17a5a46857bf2f6a6e0b418e70ab66d0be` | `df8e2d5ca267252e9a9eecdefb034c98be7357fe438deb57e7bb61b2f6dc13b4` |
| Windows 11 LTSC VM | `b278c81dbc05ee23b2c2ad0b8c627b17a5a46857bf2f6a6e0b418e70ab66d0be` | `df8e2d5ca267252e9a9eecdefb034c98be7357fe438deb57e7bb61b2f6dc13b4` |
| Apple M1 | `d0a472b31efd521acf90b00e0bd9e4568961c34b7ad06965f2683395268fa279` | `00bf91b58c635d51f01396ef1b79e8e8c1cf919057f728209d090442daa78408` |
| Linux Vivo | `603859e5bab28f0616ce908ebc2b200a63bd51f211e217b5e54da767aab9feb9` | `df35359f1b00201b490b4cefe1df43fb56b19b401bcd70dccbffd9dad2803574` |

| Platform | MCP-03 MP4 SHA-256 | MCP-08 SRT SHA-256 |
|---|---|---|
| Windows host | `72018ff401b230859190b8e2ea81c9260d04a53d0fb66928a529430a42279dfb` | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| Windows 11 LTSC VM | `70661ec357381aa876483a66be368bcee53974ac9b8c429f416fc262f1bd0d45` | `153603d159e6de2659f0be8b7821f3ccb769e1121efbede3a7d29df3ee7cb2ad` |
| Apple M1 | `d27400aaf8e088cf0e80f2aca7a5ea4d74a4f9e4ec8cb5e867676b94bd5cbebb` | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| Linux Vivo | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` | `427b7b5c4ee05ca88703fdd3fa53ae6ac6a8bc928382e1241815a826651116e4` |

The additional Windows host checks passed with the 8.3 temporary path, the video-only
voice request and the mid-word correction. Both copies kept the intended spelling and
word timing. Cutting and restoring the last occurrence yielded 240 and 480 frames at
24 fps. The real TR3-07 project rendered 219 frames in 7.3 s. The maximum mean error
of the 12 held frames versus the last source picture was 0.699/255 on the 32 × 24 sample.

Across the Windows host, Mac and Vivo packages, the additional 16× retest covered
18 exports. Both MCP and CLI preserved the 16× region in each project representation.
Every 3 s output contained 72 frames in the expected order, with all four tones.
See the platform reports for the progress indicator, gallery drop and transport clock.
The independent export test only checks the rendered file and reported timing.

The Windows host and Vivo 16× hashes matched those from `0eb4370a`. The following
table identifies the 16× outputs from these packages.

| Platform and variant | MCP MP4 SHA-256 | CLI MP4 SHA-256 |
|---|---|---|
| Windows host, all | `6b56e8dc7a86b177c3956a24e54228e6086dd6b473fb3094bc9e3c3c93c66ec7` | Same as MCP |
| Linux Vivo, all | `e6a76384374d52814b67e53f93e441e03d1fa425bce1750ad73252838e87a2df` | Same as MCP |
| Apple M1, migrated | `33e6132d3fbd387b8935ad6a44f3ce9bc4780edc26769ed31976cbddecdaa8a1` | `7ccd1439fe856d20fccc4b64dc0e783f2e5138f13a9c4c5cd276d1e94356002b` |
| Apple M1, canonical only | `db1de094542ebc748ef187f2b15b389a006c30ac18309f2b7cac816b9e598d63` | `3b0a6aa05ac3866f88ddfff5fdf035d558d0d3455e175e263cb1dbbed7472e47` |
| Apple M1, legacy only | `ef2449de9c1a9c577dccb48138a9a2c9dcd6a98709796eedb044b9e85eca8d25` | `dba3ba85a7f364885c61d0b29b7913545c3dc9193cd8f89a3ae1de726c31bd24` |

The Windows source checks passed on the same extracted revision. We ran 52 core tests,
including the corrected speed-aware export frame count, 50 app tests including the
explicit FFmpeg hold check, three CLI tests and four MCP tests. All 77 Windows tests
matching `narration` passed, including reusing words from the media library and replacing
part of a word. We separately ran the two opt-in Windows compositor tests for restoring
camera passages and rendering silence on a duplicate with a trimmed hold.

**Scope and outstanding checks.** No failures remained in the offline CLI or MCP
cases on this build. The extra 16× checks ran on the Windows host, Mac and Vivo.
The VM ran the 13 automated cases. Physical capture, real provider responses, paid
cancellation and the visual quality of newly synthesized lip-sync require separate
evidence. The offline result cannot close the desktop release checklist.

## Release retest 0eb4370a

The build from `release/v3.0.0` commit `0eb4370a2c0a3ec1d7979d35353c460dcd18af78` ran MCP-01
through MCP-13, including the opt-in local Whisper case. The Windows test harness used
Git tree `576ec8d5723a087cc2fdc984b79aa7d82be04668` with 217 verified files in `crates`.
The source run passed all 13 cases in 28.22 s. Harness SHA-256
`9fdf2b0311e71025204580b2a00b5c56d9ed33fa2372163e9d079937f27c748b`.

All the package checks used `OPENSCREEN_MCP_BIN_DIR` and separate test profiles.
The archived binaries and their extracted executables are identified below.

| Platform | Headless result | Package SHA-256 |
|---|---|---|
| Windows host (x64 ZIP) | 13 passed in 14.11 s | `c229b02a150387f0ff52b1468eb7290211c3f1df2b9cb9e2ae87f651ad63fbb6` |
| Windows 11 LTSC VM (same ZIP) | 13 passed in 61.66 s | `c229b02a150387f0ff52b1468eb7290211c3f1df2b9cb9e2ae87f651ad63fbb6` |
| Apple M1 (macOS DMG) | 13 passed in 20.06 s | `e7d27de869877fe934920eba4c3d9d6de6634ec37b35f9cc264e643261c60b50` |
| Linux Vivo (x86_64 tar.gz) | 13 passed in 18.18 s | `c0ea2dba46962a824780b336749ef3ae3c714b907b0b07544b011e485f4cb519` |

| Platform | CLI SHA-256 | MCP SHA-256 |
|---|---|---|
| Windows host | `0e9f46122d8e907e9fb8146bd35f17d0963dd0f8c7480b7ec370f99fb531618a` | `6b5594040702afb775ae2bf93240523480d31f1761a6029a863b869661b6e7ef` |
| Windows 11 LTSC VM | `0e9f46122d8e907e9fb8146bd35f17d0963dd0f8c7480b7ec370f99fb531618a` | `6b5594040702afb775ae2bf93240523480d31f1761a6029a863b869661b6e7ef` |
| Apple M1 | `d0a472b31efd521acf90b00e0bd9e4568961c34b7ad06965f2683395268fa279` | `00bf91b58c635d51f01396ef1b79e8e8c1cf919057f728209d090442daa78408` |
| Linux Vivo | `3a1423b1a8042808096cb8a44b8ac720579155fe458a3a46f09ec7aeb3785305` | `27816fd05145eb9449037608d05bd3f41a23aa0fb929c009220c22a8af77e1b6` |

**Additional 16× retest passed.** The Windows host, Mac and Vivo each exported all
three input variants through both MCP and CLI. Both speed fields in the fresh migration
contained 16. All 18 MP4s had 72 frames in 3 s at 24 fps. Each color lasted the expected
24, 12, 12 and 24 frames, in order. Decoded PCM lasted 3.008 s with all four tones.
Windows and Linux produced identical files within each platform. The six Mac files had
distinct hashes. Each passed the same decoded checks.

| Platform and variant | MCP MP4 SHA-256 | CLI MP4 SHA-256 |
|---|---|---|
| Windows host, all | `6b56e8dc7a86b177c3956a24e54228e6086dd6b473fb3094bc9e3c3c93c66ec7` | Same as MCP |
| Linux Vivo, all | `e6a76384374d52814b67e53f93e441e03d1fa425bce1750ad73252838e87a2df` | Same as MCP |
| Apple M1, migrated | `6f2e869656728c6a40093391493ab68b43983f4b53f72f6a1f3e1fb7fd6b9930` | `513b471a342f4f8cb5649939a09de7352e5d82a7910b0c4fd6f48165416a5bfd` |
| Apple M1, canonical only | `4e8a9ea226d4f5713a8b6f7f18e5f0e2ba1cc309ae79c7fa5e4f672d990f95bd` | `4fb929ea0cdadf40a353608377dcdd5d07be100d49afa73b5e86181e6c9104f1` |
| Apple M1, legacy only | `a08c9fa0e05f1b726345830b8d6930553f9423d38021d94539d835a6142ebe33` | `e646a9a673843d9e6cbfb3ce8f547ab460c0aff54654f6d6e7831393f3d5e210` |

The Windows host also replaced the “w” of “two” with “o” via `editNarration`.
The original clip returned “One too three.” and its duplicate still read “One two
three.” The word boundaries and times stayed fixed. The returned caret was between
the two “o” characters. The cut and restored duplicate produced the same 240-frame
and 480-frame MP4s as `b052770b`. The alias and missing voice checks passed again.
The 16× exports above are separate from the 13 automated cases.

Compared with the preceding `b052770b` run, the following output hashes changed.
All other MP4 and SRT hashes matched the previous run on the same platform.

- Apple M1 MP4 SHA-256 `a30a0a419a22a9ee4e63c599332fb1398d5f98afd91353bfed192738167ae356`

These results cover offline MCP behavior. Live provider generation and the desktop
checklist have separate results.

## Release retest b052770b

The build from `release/v3.0.0` commit `b052770bfdcc4a49ba415304f709db7807a96375` ran MCP-01
through MCP-13, including the opt-in local Whisper case. The Windows test harness used
Git tree `c538b8d1259ab1cc7a2e67ccc959c9b155de9486` with 217 verified files in `crates`.
The source run passed all 13 cases in 28.61 s. Harness SHA-256
`f6c191f03136034f3bfd73e14f7bf8f7a5b650784b7f615677b12046bccd94a4`.

All the package checks used `OPENSCREEN_MCP_BIN_DIR` and separate test profiles.
The archived binaries and their extracted executables are identified below.

| Platform | Headless result | Package SHA-256 |
|---|---|---|
| Windows host (x64 ZIP) | 13 passed in 14.04 s | `8c5c550c511907df874ff7c91bc42c2c11d1d0274811214c1bc2804a2f997b95` |
| Windows 11 LTSC VM (same ZIP) | 13 passed in 50.90 s | `8c5c550c511907df874ff7c91bc42c2c11d1d0274811214c1bc2804a2f997b95` |
| Apple M1 (macOS DMG) | 13 passed in 8.83 s | `433cc732aed2319826f677d9eef9a7f75fc06a70691ef254ca38168f641ab8a2` |
| Linux Vivo (x86_64 tar.gz) | 13 passed in 17.83 s | `cebed1a5f537d9b30382085e386be64c890e30be9c962c5de8ebc4a3aa3d7d47` |

| Platform | CLI SHA-256 | MCP SHA-256 |
|---|---|---|
| Windows host | `2fae51e620dd2ccd0251d174b7282d97375ac9a10614f447d840a069402154a7` | `90d6c44993ed68267c8d9f0665a8ad5aeb04807fe4919b5da527ea0937b5f456` |
| Windows 11 LTSC VM | `2fae51e620dd2ccd0251d174b7282d97375ac9a10614f447d840a069402154a7` | `90d6c44993ed68267c8d9f0665a8ad5aeb04807fe4919b5da527ea0937b5f456` |
| Apple M1 | `b01b1e0ce007b3078b3bb4014b69cd76aba3195c1a186f7e0be2a7ce715e39e2` | `686a5b08800c9cdb6c776a862fb9c42dbb97b4cede4030f0fe902806ca544f4a` |
| Linux Vivo | `5ffa66567df78bfd6b3437f4121530d1157313d78f24044a87e9d9b7eb41afa6` | `9a8d4f858d8ade3196379e47238990495d6fc79379129bb13e0a5d88ec5583ab` |

The Windows host reran the 8.3 alias and missing voice checks from `5a2519b5`.
MCP-10 refused the write in the redirected cache and the silent clip requested
a reference voice or preset.

To check the effect of a cut at the end of the project, we also used the 10 s
video-only clip from the Mac test on the Windows host. We duplicated the clip, cut
the complete second occurrence including its pauses, read back its cut marker and
exported a 320 × 180 MP4 at 24 fps. Restoring that marker recovered the text and
the full duration. Decoding the exports from both `5a2519b5` and `b052770b` gave 240
frames after the cut and 480 after restoration. The separate desktop check verifies
the playback counter against those durations. The 240-frame and 480-frame
exports had identical hashes across both builds, respectively
`4e643276919e167896ffc131127eac07334331ae2974685d7906240d90c0f99c` and
`2805f55c421474e5ffd7cf20d5b10efcae26daeb419f66557d2cb2517cab57a3`.

**Additional 16× check failed on Windows.** Migrating the 2.5.0 input preserved
`legacyEditor.speedRegions[0].speed = 16` while writing `8×` to the corresponding
`timeline.speedRanges` entry. Even with a separate copy containing only the canonical
16× region or only the legacy 16× region, both scene tools reported 8×. All six
exports had 96 frames over 4 s with a full second of each color. Their MP4 SHA-256
was `b733c40ea99afe75c601fdb936517fa6df059209be2fb6825979111f9958f9e4`.
The Vivo package also produced 96 frames in 4 s from the migrated input via both
entry points. Its MP4 SHA-256 was
`cefd82d845f1a80eafab8f7c86d2afaabd1dd9add67a2a709cb46c46f9995fae`.

Compared with the preceding `5a2519b5` run, the following output hashes changed.
All other MP4 and SRT hashes matched the previous run on the same platform.

- Apple M1 MP4 SHA-256 `01aa4517d0648430c03fe9a2a332ac782f4d43b0aaebcf99dfcc4e877a9f794e`

These results cover offline MCP behavior. Live provider generation and the desktop
checklist have separate results.

## Release retest 5a2519b5

The build from `release/v3.0.0` commit `5a2519b5e8695bf75e12a889e3fc1c45ade9ce75` ran MCP-01
through MCP-13, including the opt-in local Whisper case. The Windows test harness used
Git tree `c1712fa65694b70078cca2955df4ff2d2283892c` with 217 verified files in `crates`.
The source run passed all 13 cases in 29.35 s. Harness SHA-256
`979c95b1a35633537dcc093e87b0f642af138be46e9f6809571bb8a4b7d6b34d`.

The Windows harness now resolves the long name and 8.3 alias of the external directory
independently, without traversing the junction. The RPC still must refuse the write. Each
packaged run used `OPENSCREEN_MCP_BIN_DIR` and its own disposable profile.

| Platform | Headless result | Package SHA-256 |
|---|---|---|
| Windows host (x64 ZIP) | 13 passed in 14.62 s | `b2757c3228ee8d318bd01bdda1e03ff4b2536b067190e5b5e3e637235edbdc09` |
| Windows 11 LTSC VM (same ZIP) | 13 passed in 45.67 s | `b2757c3228ee8d318bd01bdda1e03ff4b2536b067190e5b5e3e637235edbdc09` |
| Apple M1 (macOS DMG) | 13 passed in 19.47 s | `cce44769f76f172759e629506ccb30ca5f308c316749f5a7b35302332ee6fcac` |
| Linux Vivo (x86_64 tar.gz) | 13 passed in 17.72 s | `508e37f7843430cc2fd768061f7cac6998d9062330b805003edaa841c2199df5` |

| Platform | CLI SHA-256 | MCP SHA-256 |
|---|---|---|
| Windows host | `dac835ff8686182ea28681315adb32ee436b40b0d4856445844856202ab1e242` | `c8d2461ee726c1e4ebbc831091fb01e53bc74f8c7de2b73f6e6022b9168c2c7f` |
| Windows 11 LTSC VM | `dac835ff8686182ea28681315adb32ee436b40b0d4856445844856202ab1e242` | `c8d2461ee726c1e4ebbc831091fb01e53bc74f8c7de2b73f6e6022b9168c2c7f` |
| Apple M1 | `9e36ab972e9cf1fb2b4abc15f3af88a1f054ce405211fc13dbd25c15d2e67e91` | `f8094ae058600b041304ec6184713ca2cf0b8d02f2236fd9cedeb8d38dc3b249` |
| Linux Vivo | `adbab1336d864e8faa543883c5095cc427361f0b1a3237e6388f210d2f943eaa` | `e788ab4f46f03f9959dbee8b90a4315c1114ba0c10e00e4831f713f4dec01f20` |

The host suite included the original TR3-07 variable-rate recording. Each package
exported 50 frames at 320 × 180 via MCP and 50 at 180 × 320 via the CLI. The
harness probed the MP4 dimensions and checked the decoded content of every frame.
The host also reran MCP-10 with a temporary directory’s 8.3 alias to reproduce the
failure from `bd3387a0`. The server refused the write, the external directory
remained empty and there was no change to the project. PowerShell was found through
its system path with only the package and Windows directories on `PATH`.

A second check used the Mac TR3-23 project with one video-only clip. The editor
had marked “One two three.” at 2 s for voice generation. With a fresh profile and
no API key, the prior build proposed one voice clone from that silent clip. The corrected
`reviewNarration` reported `ready: false` and requested a key and a voice sample
or preset. It left the project unchanged. There was no generation request.
The clip had SHA-256 `afdbbfe1385607bc31df27d245420fc30dfc6c5204c82fd2e6e2a5dd5a4335dc`.

Compared with the preceding `bd3387a0` run, the following output hashes changed.
All other MP4 and SRT hashes matched the previous run on the same platform.

- Apple M1 MP4 SHA-256 `f0ae0753b3de21d8b88b15a53c0eb671b7043abc1762813dd08bd5c935b16e26`

These results cover offline MCP behavior. Live provider generation and the desktop
checklist have separate results.

## Release retest bd3387a0

We reran MCP-01 through MCP-13 against `release/v3.0.0` commit
`bd3387a019fe7ccac1c4ae9ba5cb2fd2f5f9fbeb`. At this revision MCP-05 tested 320 × 240 on both
entry points. The small portrait and landscape checks were added later. Windows PowerShell created
the test junction. The VM's mount protections stayed enabled. Before packaging, a
targeted retest of MCP-10 on the Windows VM confirmed that the updated runtime rejected
the redirected cache and left the foreign directory and project unchanged.

The Windows harness was compiled from a fresh release extraction. All 217 tracked files
in `crates` matched Git tree `73407b38b1140046889522dda36ddb4483a158ee`. The source run
passed all 13 cases in 31.06 s. The harness SHA-256 was
`83418bb562f90cb9824f45814306124616f85f72e5058d9059a44f76d9bbf5c4`. Packaged runs used
`OPENSCREEN_MCP_BIN_DIR` and the native FFmpeg and Whisper executables. Each run used a
separate profile.

| Platform | Headless result | Package SHA-256 |
|---|---|---|
| Windows host (x64 ZIP) | 13 passed in 13.81 s | `05c45ff4b69aa970a0080e6e6361af7df76594bce2d8584bad733d6657258940` |
| Windows 11 LTSC VM (same ZIP) | 13 passed in 60.50 s | `05c45ff4b69aa970a0080e6e6361af7df76594bce2d8584bad733d6657258940` |
| Apple M1 (macOS DMG) | 13 passed in 22.57 s | `a1e0b6c4c1dfd6f4e41bc97204236daea57b28a8b5b1803355521ed71fae0503` |
| Linux Vivo (x86_64 tar.gz) | 13 passed in 16.28 s | `27c78eaf972cffbedce83f3bc400602b3bbba7f07d5a8eb4cf33ba61569d1dd5` |

The following hashes identify the extracted executables. Runtimes and artifact hashes
can differ across hardware and encoders. Compare the decoded result with the fixture.

| Platform | CLI SHA-256 | MCP SHA-256 |
|---|---|---|
| Windows host | `c5ad46c040c8ec258c740263cd6bb9ed75c52e4fd3675c05f7b0a265473dd189` | `cd70ce6fc01921d656878c792d8b3c95b74db33e85a56eb0210a58a6ae23c5b9` |
| Windows 11 LTSC VM | `c5ad46c040c8ec258c740263cd6bb9ed75c52e4fd3675c05f7b0a265473dd189` | `cd70ce6fc01921d656878c792d8b3c95b74db33e85a56eb0210a58a6ae23c5b9` |
| Apple M1 | `1ed487152a5ea1d118f331da28fa61f797c75e3112017e70eca49e9f221fd1ea` | `ba6b24465b4e8bd5c0a372f9a6a434900f840c7bd1b2a7ca6d14880dbc56f5c2` |
| Linux Vivo | `87406e5ea82606d914fb6fa13900787b25dc559d023f5198b2e472e493d659d4` | `04157319aa7413121b0cb715205d4cd3ace57c82bef156e42767c7b4cedb7061` |

| Platform | MP4 SHA-256 | SRT SHA-256 |
|---|---|---|
| Windows host | `72018ff401b230859190b8e2ea81c9260d04a53d0fb66928a529430a42279dfb` | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| Windows 11 LTSC VM | `70661ec357381aa876483a66be368bcee53974ac9b8c429f416fc262f1bd0d45` | `153603d159e6de2659f0be8b7821f3ccb769e1121efbede3a7d29df3ee7cb2ad` |
| Apple M1 | `680d536a79b42e0a4b1257ea0adbe5803d1c2949dcee859371f7c3ab7490d54e` | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| Linux Vivo | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` | `427b7b5c4ee05ca88703fdd3fa53ae6ac6a8bc928382e1241815a826651116e4` |

On the Windows host, the extracted package rendered 110 H.264 frames at 25 fps
with 4.4 s of AAC audio. Its delivered files matched those from the source build.
Local Whisper recognized 22 words on the duplicate and produced four cues. The separate
TR3-07 project from the VM rendered 219 frames at 30 fps. Comparing all 12 hold frames
with the last real picture found a maximum mean error of 0.699/255 on the 32 × 24 sample.

On the 1024 × 768 Windows 11 LTSC 24H2 VM the same ZIP passed the strict junction
refusal and all other cases, including the actual VFR recording. The process `PATH`
contained only the shipped files and Windows directories. PowerShell was resolved
by its system path without adding `$PSHOME`.

Decoding the two Windows MCP-03 outputs showed the same 660 Hz tone, identical mono
PCM at 16 kHz and a blue camera on frames 0 through 9. Across 110 frames, the mean
absolute RGB difference was 1.82/255. The SRT text and cue order matched. The first
cue began at 9.870 s on both machines. The boundary between cues one and two was
11.810 s on the VM and 11.870 s on the host. The last cue ended at 18.030 s on
the VM and 17.770 s on the host.

A separate VM export used two 0.4 s copies of the insertion followed by 4 s of screen
recording. The first copy kept only the voice. The second kept only the camera.
The camera returned over six frames, consistent with the 0.2 s layout transition
from `NoWebcam`. At 30 fps the inset began at zero width on frame 12. Its center
changed color on frame 13. The solid blue region reached 12 × 12 pixels on frame 14,
then 52 × 52 on frame 18. It disappeared at frame 24. The 144-frame export had SHA-256
`3eafc1be0ec5e5b67fbdfa9738a837e77503d6ae661e2acc81cb3128ccb4a89a`.

MCP-10 also exposed an issue specific to the Windows CI runner in run `50202046309`.
Its temporary directory used an 8.3 alias and the junction reported the long path.
A second run on the Windows host reproduced this with the scratch directory’s existing
8.3 alias. The harness rejected two names for the same target before calling the application.
For the retest, compare the target returned by `read_link` and the disposable directory
after normalizing their paths independently. Never traverse the junction itself.

The Mac and Linux checks used the synthetic VFR recording without the optional VM source.
Both exported 110 frames at 25 fps over 4.4 s. The Mac MP4 was 1,151,018 bytes. The Linux
MP4 was 347,737 bytes. The Windows host and Mac SRT checksums matched. On Vivo the same
words were present, with the timing difference documented in the earlier runs.

These cases covered local recognition, synthetic cached renders and provider refusals.
The microphone timing fix and the quality of newly generated voice and lip-sync require
separate checks in the desktop results log. A passing headless run alone cannot authorize
a release.

## Earlier headless runs

The following entries describe earlier 3.0.0-rc.1 builds. A short set of passing checks
does not cover later additions.

| Build and platform | Observed coverage |
|---|---|
| Windows host, `24f65895c975e508085171452d38e51d29086264` | MCP-01 through MCP-06 passed. NVENC H.264 and AAC, 110 frames at 25 fps, 4.4 s. The decoded MP4 contained the expected 660 Hz tone and camera overlay. MP4 SHA-256 `32d4898674be7d110cf52a49513da2014b13f3a99dd03816434151f9236595e3`. This was a host run outside the Windows VM. |
| Linux Vivo, `239896455f4fee889f1dfbf63fa8bb238c6cdd10` | MCP-01 through MCP-05 passed. VAAPI H.264, 25 fps, 4.4 s. MP4 SHA-256 `78b42292d0963bd25462566513bfe3df30a6f51c505b1bca20f4b568dbd2c1e0`. |
| Apple M1, macOS 27.0.1, working build `cliMac4`, 18 December 2026 at 01:17 Paris time | MCP-01 through MCP-06 passed. MP4 SHA-256 `5b301d7bec45f00204703902eb551a5d001e0a3ad13609391dda59f399c8d5ef`. The working copy had no pinned commit. |

On 18 December 2026 the following working builds also ran MCP-07 and the opt-in MCP-08.
The fixture was a synthetic English recording with SHA-256
`c2b62330eb58791d0caf7b49952689cbd0efbc2f44c02d80874737910c763771`.
The hashes identify the tested executables, including changes made after the preceding commits.

| Platform and build | `openscreen-mcp` SHA-256 | Checks |
|---|---|---|
| Windows host, 01:31 Paris time | `d58e2c93a241e8b2227926c77262eb3548c3feef1b50dae93187ecb150c9c0f4` | MCP-01 through MCP-08 passed, including a 9.408 s WAV take. |
| Vivo, Ubuntu 24.04.4, 01:31 Paris time | `0bcff87ece905c8b86882b066920d1502aaf13133c9b0bfb7436d8f60afc266a` | MCP-01 through MCP-08 passed, including a 9.408 s WAV take. |
| Apple M1, macOS 27.0.1, `cliMac5` | `b6b19d36c3b3dd128417e9f9b5475de12e0b2624f69a5a7b42aea0aa4cacccbe` | MCP-01 through MCP-08 completed. The image check below invalidated the MCP-03 result on this build. |

The Mac `cliMac5` export had a 3.96 s black screen after the 0.4 s insertion. The earlier
test had only checked frame count, camera placement and audio. After fixing the MPEG-4
Part 2 decoder selection, `cliMac6` passed MCP-01 through MCP-08 with the additional image
and motion checks. FFmpeg found no black spans. The retested MCP executable SHA-256 was
`25eb524c346c1f862392d077a3169b39c40a3cfbd5ddee38abcfb2dff1a445a8`.
The exported MP4 SHA-256 was `786a615e06e90dfd9db3e2297f2e1efa4d8a9a2fc666454da8e2a96ee1becf82`.

All three runs returned the same 22 words across four cues. The first cue began at 9.870 s
on the second occurrence. The last cue ended at 17.770 s. The boundary between cues two and
three differed by 80 ms, at 14.630 s on Windows and macOS and 14.710 s on Linux. For local
speech recognition compare the words, cue order and timestamps across devices. A checksum
difference alone cannot distinguish a timing change from a missing word.

### Pinned source build `aaa66cfdc0228f4b0b1fdd1dc6d404eb7a3dd8a7`

This build predates MCP-11 and MCP-12. The checks include full screen-content detection and local
Whisper recognition. On Windows the junction check used a disposable profile and a
separate stdio process. The Rust suite includes the analogous symlink check on Unix.

| Platform | Result | `openscreen-mcp` SHA-256 | MP4 SHA-256 |
|---|---|---|---|
| Windows host | Nine stdio cases passed in 18.66 s. The separate junction check refused the redirected cache and left the foreign directory empty. | `6395da27492584fc38fd452dc5436230123aa45db34dd41bfda7299a903c1070` | `72018ff401b230859190b8e2ea81c9260d04a53d0fb66928a529430a42279dfb` |
| Linux Vivo | All ten stdio cases passed in 42.21 s. | `b458648c25ef0a410f48e16fe63be0bb4017056454525ad48cd71f3c888a294b` | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` |
| Apple M1, macOS 27.0.1 | All ten stdio cases passed. | `8d2d17752e361c72ccf859015332430360aa3a9e8514496b328728df3fe560e8` | `0dbdc5a348bc1bd42e3d3c42cdc0f7ad84719cfe1e4165a6f0c7921471abd14a` |

### Final-frame regression from TR3-07

The Windows VM's 2.5.0 recording ended at 7.634367 s. The last decoded frame began at
7.617700 s. The saved frame rate was zero, and conversion to 30 fps discarded the one
available input frame before padding it. The resulting container had no video stream.
The fix decodes a short interval leading up to the cursor, extends the last actual frame
and applies output frame rate conversion after padding. The renderer widens the interval
if no picture was available, then checks the rendered stream before publishing.

On the Windows host, the disposable project exported 219 frames at 30 fps, or 7.300 s,
including the original 0.745 s cut and the new 0.4 s hold. Over all 12 hold frames the
largest mean absolute RGB error against the last real picture was 0.699 on a 0–255 scale
at 32 × 24. The test read the original project again to verify it was unchanged.

### Pinned source build `c790f2d96c4e70b4d9fc63f3c8e58e19f15e8e53`

The Windows host passed MCP-01 through MCP-12 in 28.76 s. This run included a real NTFS
junction, both temporary avatar samples, local Whisper, the synthetic VFR case and the
Windows VM recording. SHA-256 for `openscreen-mcp.exe` was
`8ef49949dd248d41d3254f376903988f8fb92320fabd2d7b8f1b325643d89357`.
The CLI hash was `481b61b779a396cf56ee93e7d488a5aad19991453774c7b2520117328aea35b3`.
The MP4 hash was `72018ff401b230859190b8e2ea81c9260d04a53d0fb66928a529430a42279dfb`.

The same 12 checks were then run against the optimized binaries with
`OPENSCREEN_MCP_BIN_DIR`. The MP4 contained 110 frames over 4.4 s at 25 fps on each
platform. Only the Windows host ran the optional VM recording comparison. Linux and
macOS used the synthetic VFR source for MCP-12.

| Binaries | Result | `openscreen-mcp` SHA-256 | MP4 SHA-256 |
|---|---|---|---|
| Windows host, extracted release package | 12 passed in 14.43 s | `4d025bd3fb0cfcb9f73338445c16b1c2df2b4d53181451ff45c76d77b477310a` | `72018ff401b230859190b8e2ea81c9260d04a53d0fb66928a529430a42279dfb` |
| Linux Vivo, extracted `usr/bin` | 12 passed in 18.42 s | `07528e2ca881502f59df9578c00a9aab476a059143e088914005f845a9e99688` | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` |
| Apple M1, extracted `Contents/MacOS` with an additional local audio mix fix | 12 passed | `8519404e29c93a0a549cc13a0388adf4cc43bfa9d93cad95a79e3738c041f2cd` | `4e8de9d4c21541038d8731d14c3f709dfc9cddc863fb8811967337b150e69d9f` |

The Windows ZIP SHA-256 was
`50baf8500d173e47ec30092287450fb67f6aeb7ede2f86e7bcb5c4b911aa2aeb`.
The same tests passed before packaging in 13.24 s. The CLI and MCP checksums matched
the extracted copies and the packaged run used its own FFmpeg and Whisper executables.

The Mac image included additional edits to `compositor/src/audio.rs` and
`compositor/src/pipeline_macos.rs`. Its DMG SHA-256 was
`6e8d9ca552413fe0a396d31deee12d052f36061d90aae5bd284dc77951a10796`.
A clean build still needs a retest after integration.

The previous Windows package, SHA-256
`25716a78556c1bd284eab1329befe4c9528c7b4e7e0161d9d3ce7afafce7a96c`,
passed MCP-01 through MCP-10 in 9.12 s. It failed the new synthetic MCP-12 check with
`Stream map '' matches no streams` on the final insertion. The test used the extracted
binaries, the shipped FFmpeg and an isolated PATH. MCP-11 had not been implemented.

The later MCP-13 check exposed a missing read-only guard in `ensureAvatarIdleLoop`.
In a clean profile the legacy tool reached the setup check and returned
`avatar_not_configured`. A read-only session must refuse before checking for a portrait
or provider key. The test requires no network access or live provider account.

After adding an early permission check for the four legacy provider tools, the Windows host
passed all 13 cases in 27.24 s on the working build. Both executables returned
`consent_required` for nine calls each. No live synthesis or physical capture was tested.
The packaged retest is recorded below.

## Native RC 3.0.0-rc.1 from `aba007c303b129588fba22be8dfc4ff4feb64571`

The Windows host verified all 217 tracked files in the extracted `crates` directory
against the release commit before building the test executable. The tree ID was
`ccfa3522b9c01c53d8f279882cef212c0e1b30f4`. The rebuilt `narration_stdio.exe` had
SHA-256 `0806409a54447fcf75aaab39aaa8bae26783d3fb6a2f3c951e34745490eb47d3`.

The source build passed MCP-01 through MCP-13 in 28.70 s on the Windows host. It used the
two native stdio entry points, local Whisper, an NTFS junction and the original TR3-07
fixture in addition to the synthetic VFR case. The rendered VM project had 219 frames
over 7.30 s. The last-picture comparison again measured 0.699/255 at worst. Both
read-only sessions refused all nine protected operations. No provider request was made.

Two separate native Windows export tests ran on the same Rust sources with D3D11 and
NVENC. Restoring one camera overlay preserved its neighbour and the screen. The duplicate
and trimmed insertion case had 146 frames, zero decoded RMS at 2.300 s and 3.257 s and
audible samples before and after those intervals.

### Windows x64 package

The ZIP passed SHA-256 verification before extraction. On the Windows host, we set
`OPENSCREEN_MCP_BIN_DIR` to the extracted folder and limited `PATH` to that package
and Windows system directories. The harness launched the packaged CLI and MCP server
with the shipped FFmpeg and Whisper server. All 13 cases passed in 13.88 s, with no
filter or skip. This result is independent of the Windows VM Computer Use pass.

The extracted binaries passed both regressions that had failed in the earlier archives.
MCP-12 retained the actual final picture. MCP-13 refused the legacy idle loop before
checking avatar configuration. The MP4 held 110 frames of H.264 and an AAC soundtrack
over 4.40 s at 25 fps. The encoder used NVENC after the unavailable AMD encoder was
skipped. Whisper recognized 22 words on the duplicate, exported four SRT cues and
kept a 9.408 s WAV take. The MP4 and SRT matched the source build byte for byte.

| File | SHA-256 |
|---|---|
| `OpenScreen-3-Windows-x64.zip` | `63477a5e74d81bc3276473c8e36d1b927fcdf9474e9cbaad9a6bfa10373e1b70` |
| `openscreen-cli.exe` | `76641a187c6bd9d682624a0d00f32921a4e4df1475c4ce2559a95eb14162badc` |
| `openscreen-mcp.exe` | `bf39656f57077ad92df08a33f4156dc4208055a0cbae3c0fc3ebebb1cec5cd11` |
| `mcp-insert-export.mp4` | `72018ff401b230859190b8e2ea81c9260d04a53d0fb66928a529430a42279dfb` |
| `mcp-whisper.srt` | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |

### Windows VM regression in MCP-10

The same archive exposed a different failure on the VM. The first test run lacked Windows
PowerShell on the isolated `PATH`. Once PowerShell was available, the harness tried to
follow the junction to verify its target. The OS blocked traversal with error 448 before the
RPC. The updated harness reads the reparse-point attributes and link target directly.

That exposed a separate runtime issue. The server tried to create the cache directory
before checking if the path was a junction. The VM rejected the operation with error 183
and the RPC lacked the expected `invalid narration cache directory` diagnosis. The VM
therefore failed MCP-10 on this archive. The fix inspects the existing directory entry
first, rejects linked paths, creates the directory only when missing and keeps the
canonical path check on all platforms. No VM security policy was changed.

### macOS and Linux packages

The same release commit supplied both packages. Each platform set `OPENSCREEN_MCP_BIN_DIR`
to the extracted directory, used the local Whisper model and ran all cases with
`--include-ignored`. Both exercised the Unix symlink check and the synthetic VFR recording.
The optional Windows VM source comparison ran on Windows only.

| Package | Result | Package SHA-256 | `openscreen-mcp` SHA-256 |
|---|---|---|---|
| Apple M1, `Contents/MacOS` in the DMG | 13 passed in 20.66 s | `482cc33a6d6472007113bcf8a3ec34e43dc044f20f37b0e621fe888e6c892447` | `aea87e4ce126b2cf142b40d4c419819d0424fc9e5e206bb2e9557fdcb3eef2de` |
| Linux Vivo, extracted `usr/bin` | 13 passed in 16.72 s | `c68a2d68551a929e6870537a783970fdd37c7a77a86a4540aa5170224d325e7f` | `bb24e410dae7d40a9fd3155e675105f83d5e9c25b82d4e3673a59897024e9f9e` |

Both MP4s had 110 frames over 4.4 s at 25 fps. The Mac used 52.103 frames per second
of encoding throughput. The media frame rate was 25 fps. The two platforms produced
different video bitstreams and the same SRT timing differences as in the early tests.

| Platform | `openscreen-cli` SHA-256 | MP4 SHA-256 | SRT SHA-256 |
|---|---|---|---|
| Apple M1 | `5b73821eda1d5d9a733e3688b863269f594af4e5c758fa6bc96acd70fb14e838` | `063b78011fc2fec007e2cd5696952a23dd71ebaf8b63a933eef22838cbe905be` | `a2fcbd0c980128f5070ad05492ef456d28ec642476f004f1b44339820fce494c` |
| Linux Vivo | `41f4a87ca0cfee941ef4a95c7de559ad36694a95ac282f99cd5ca6df89668a29` | `6561af81e350d0bb1e99e61411f241307f0a2214cc3cc96d38d2e67efdda59aa` | `427b7b5c4ee05ca88703fdd3fa53ae6ac6a8bc928382e1241815a826651116e4` |

These checks did not capture a physical camera or microphone, exercise a paid provider
or verify real-time UI interaction. See the [release checklist](manual-e2e-checklist.md)
for those results. Keep the desktop and headless outcomes separate.

## SDK client and independent decode checks

On Windows, the repository's `@modelcontextprotocol/sdk` 1.31.0 client connected
to each packaged stdio executable in rc.1 at `79b926b6`. Both advertised 35 tools.
Each run created a separate disposable project, took a checkpoint, imported A with
a camera and duplicated the occurrence. Local Whisper recognized six words on the
second occurrence only. Previewing a seven-character insertion (“Début 🎤”) left
the revision unchanged. Applying it extended the project by 0.8 s. The first caption
ended at 0.8 s and the recording captions appeared only on the duplicate.

Review used the supplied synthetic WAV and video with request scope. It reported one
voice passage, 0.8 s of camera work and the missing provider key. No paid task ran.
The current edit exported before generation. Visual inspection showed a held picture
and the inserted caption at 0.25 s, the filmed camera after the hold, and a caption
on the second occurrence at 14.5 s. Each run returned the same revision before and
after export. Independent files from the two sessions matched byte for byte.

| Output | SHA-256 |
|---|---|
| MP4, 640 × 360, 596 frames at 24 fps | `76901f785cfe05f910d7941599478241a74381a56a86f805b7c5d2fb8c0be2d0` |
| SRT, three cues | `8b40d88c74235aa54ead15083ae5f5dc870d733b5defd9e6743ebc0d3787996e` |

Running the newer MCP-14 against the frozen Windows ZIP exposed a failure.
The response set `voiceRequested` on a space and line break. The paid worker
already filtered empty strings. The additional test above passed on integration.

The Windows MCP-03 MP4 exposed the same clock issue as [the short webcam](rc3-windows.md#windows-checks-after-the-cut).
For the 25 fps synthetic motion pattern we decoded all 99 frame pairs after
a ten-frame hold. On rc.1, the luma change dropped below 0.2 on a scale of
255 at frames 11, 15, 18, 21, 24, 29, 35, 41 and 57. On integration the minimum
change was 1.354 and all 99 pairs showed motion. This comparison applies only
to the continuously changing test pattern.

## SDK over loopback HTTP

The Windows SDK client also exercised the streamable HTTP transport. Each process
used an ephemeral port on 127.0.0.1, a new bearer token supplied by environment,
an isolated profile, local speech recognition and no provider credentials.
We tested `openscreen-cli mcp` and `openscreen-mcp` on both W14 and the
[0037f412 package](rc3-windows.md#integration-package-at-0037f412).

All four runs discovered 35 tools and completed the same import, duplicate,
transcribe, preview, insert and export sequence as the stdio client. Submitting
the reviewed work with `allowPaid: false` returned a tool error. The saved
revision remained unchanged. The two HTTP binaries on each build returned
byte-identical MP4s and SRTs. The W14 exports matched stdio above. The
0037f412 MP4 had SHA-256
`b79aa74a0f3e60518facb5e8e311c39d966980fe5741b098af011d00c92fcc83`.
The subtitle hash matched across builds.

### Local generation and rollback

We also ran the [240-passage job](rc3-windows.md#offline-background-job-on-the-frozen-windows-zip)
in its original order, with the W14 standalone server and the 0037f412 CLI
server. A first test profile with only three audio setting fields failed
preflight. The settings reader fell back to the default voice model.
With a complete test profile copied from the application settings format,
both servers reported 240 hits and zero billable requests.

After `createCheckpoint`, `generateNarration` applied 240 passages.
`getNarration` returned the original text, 240 generated voice markers and
no new work on review. Both servers exported the same 200 s MP4 at 320 × 180,
24 fps, 4,800 frames. All 240 frequencies were present in source order
and the 240 measured gaps were silent. The decoded picture restarted the C
counter at the first 10 s boundary and continued through the final occurrence.
The MP4 SHA-256 was
`30ca5cf8f0686d563cbe50e1fa7dc69b16c63f193947ec7ea20a8e3f363b734e`.

`restoreCheckpoint` restored the initial text and request list with zero
generated voices. A fresh review found all 240 files cached. This run exercised
speech fitting and media application. It did not synthesize a real voice, move
a face, capture physical devices or submit work to fal.ai.

## Integration packages at 81a4c470

The [build](https://github.com/getopenscreen/openscreen/tree/81a4c470a966111b92315eba98c6982a2dc5f0c7)
includes the fix for [MCP-14](#additional-test-after-the-cut). All four runs used
the executables extracted from Actions, with the local Whisper case enabled.

| Machine | Stdio | Time | Package and desktop evidence |
| --- | --- | --- | --- |
| Windows x64 host | 14/14 | 15.17 s | [ZIP](rc3-windows.md#integration-package-at-81a4c470) |
| Windows 11 LTSC VM | 14/14 | 57.05 s | [Same ZIP](rc3-windows.md#integration-package-at-81a4c470) |
| Mac M1 | 14/14 | 7.79 s | [DMG](rc3-macos.md#integration-package-at-81a4c470) |
| Vivo Linux | 14/14 | 13.21 s | [Archive](rc3-linux.md#integration-package-at-81a4c470) |

The Windows standalone server also repeated the [cached job over HTTP](#local-generation-and-rollback).
All 240 requests were cache hits. Applying the results produced the same
4,800-frame MP4 with SHA-256
`30ca5cf8f0686d563cbe50e1fa7dc69b16c63f193947ec7ea20a8e3f363b734e`.
Restoring the checkpoint removed all 240 applied voices. A new review still
found the cached audio. Fresh provider requests and physical input remain open.

The Windows SDK client also repeated the [import and subtitle check](#sdk-over-loopback-http)
with both executables over stdio and HTTP on 81a4c470. All four clients saw
35 tools and exported the same MP4 as 0037f412. All four SRTs had SHA-256
`8b40d88c74235aa54ead15083ae5f5dc870d733b5defd9e6743ebc0d3787996e`.
The two HTTP runs verified refusal of the uncached generation and an
unchanged revision.

## Restoring a duplicated take

This additional test uses [MCP-02](transcript-v3.md#run-the-headless-checks)
and the [TR3-18 recording workflow](transcript-v3.md#record-inside-the-transcript).
Use an isolated directory and the SDK with edits enabled. Keep the synthetic
recording, project and camera samples local.

1. Append a 10 s silent clip C. Recognize a test WAV with local Whisper.
   Our take lasted 3.329251700680272 s and had the text “1, 2, 3.”.
   Use `take` with `voicePath` and `overtype` at 1.75 s. Duplicate C,
   enable Bold captions and export 512 × 288 H.264 at 25 fps, SRT and WebVTT.
2. Select all three words in the first occurrence and use `erase`.
   Confirm the total remains 20 s. Only the second occurrence should be
   audible. The 1.750–5.079 s cue should disappear and the 11.750–15.079 s
   cue should remain. Check the duplicate's clip ID.
3. Re-read the sheet and restore each erased marker on C with its current
   source start and clip ID. Repeat the exports. Compare the decoded audio
   with the reference, even if the captions are identical.

**Failure reproduced on the frozen Windows ZIP and 81a4c470.**
Restoration produced three audio fragments for the first take, with offsets
0, 1248 and 2496 ms, plus the untouched duplicate. The second and third
words should have started 1248.469 and 2496.939 ms into the same WAV.
The first 10 s had a maximum absolute sample error of 0.769 on the decoded
mono float32 signal. The cues matched despite the error. A separate export
after erasing the first passage on 81a4c470 contained 200 GIF frames at
10 fps with no loop extension, as requested.

**Local correction** `6db5284ec831a3a0ceb4a8d047cc9c476fda1f28` saves
the original take before splitting and rejoins contiguous fragments on
restoration. A core regression test failed before the change with four tracks
instead of two. It now covers forward and reverse recovery, a middle word
and an independent gain change. Both Windows exports contained 500 frames.
The MP4s matched byte for byte and all 960,512 decoded mono float32 samples
matched. The two SRTs and two WebVTT files also matched within their formats.

| Windows output | SHA-256 |
| --- | --- |
| Local corrected MP4 before erasure and after restoration | `7ae3bf47639aa00ccd23c46dce3a8fb91802dc90e8f91ae78b4e01dcb5227a69` |
| Reference and corrected PCM | `6964f0f54d679858bf4f1490276727abab2266f068a5bdcdd16263de7cbd0347` |
| PCM restored by rc.1 and 81a4c470 | `173d8e460886cc52890a65900e32f24776511c1c330b16ba8ffdc03aeb801301` |

## Integration packages at 1720b0e4

The three [native builds](https://github.com/getopenscreen/openscreen/tree/1720b0e49e1d934641b247f211079aa7c87897f2)
passed their packaging workflows. Each run below used the packaged commands
with local speech recognition and no provider credentials. All 14 scenarios
ran at each location, including the whitespace regression case added after
the cut. The same cases on four machines give four independent runs.

| Target | Stdio | Duration |
| --- | --- | --- |
| [Windows host](rc3-windows.md#integration-package-at-1720b0e4) | 14/14 | 13.38 s |
| [Windows VM](rc3-windows.md#integration-package-at-1720b0e4) | 14/14 | 44.69 s |
| [Linux Vivo](rc3-linux.md#integration-package-at-1720b0e4) | 14/14 | 22.81 s |
| [Mac M1](rc3-macos.md#integration-package-at-1720b0e4) | 14/14 | 17.37 s |

In addition, Windows and Linux repeated the duplicated-take test above.
The Windows VM also restored the words from the editor and reopened the file.
The exported audio matched the reference in each case. Linux repeated the test
with reverse order and with only the middle word erased. This verifies recovery
of an existing recording. It leaves paid voice creation, lip-sync synthesis and
the provider's cancellation path open.

## Cancel an accepted queue request

The shared provider adapter in `92864fc7f6d8848b875a2be2ee2588a7119b234e`
was exercised on the Windows host. A local HTTP server accepted a job
for a model variant and returned a different app path for cancellation.
The new regression test first timed out waiting for the stop request.
It passed after the fix for three responses.

| Simulated stage | HTTP response to the stop request | Local outcome |
| --- | --- | --- |
| Waiting in the queue | 200 | One PUT to the ticket's cancel URL, no download |
| Processing | 202 | One PUT, no further polls or download |
| Completed before the stop reached the server | 400 | One PUT, local cancellation preserved |

A separate test rejected an unrelated origin, another request ID, a
status URL and a missing URL. A normal job still reached the download
stage. All 53 default application tests and the opt-in FFmpeg hold
test passed. Clippy passed for all targets in the six native crates.
This exercises the provider adapter used by the desktop worker. It
does not add an MCP stop tool or establish that a live provider stopped
a model. See [TR3-27](transcript-v3.md#generate-cancel-and-restore).

## Speed, cuts and subtitle timing

On 18 December we edited a 45 s project in the Windows VM using the
frozen rc.1 ZIP. The five occurrences lasted 12, 6, 10, 12 and 5 s.
D was a duplicate of A. A played at 2× and B had a cut at 3–5 s in
its source. The transport read 37 s. Clicking 12 s on the vertical ruler
showed C at 2 s. Playback crossed from C to D at 20 s. Restoring B put
the same position in C two seconds later. Undo put the cut back.

At 3 s into C, pressing Ctrl+Delete twice recorded two adjacent source
intervals at 3–4 and 4–5 s. A single margin marker represented both.
The transport read 35 s. We saved a copy before restoring the marker.
Restoration reopened 2 s in C and left B's cut untouched.

The saved copy went through the packaged standalone MCP server using
the official client over loopback HTTP. Only the test asset paths changed
between guest and host. Inspection reported two visible cut groups. The
project and its revision stayed unchanged through SRT, WebVTT and MP4
exports. **The RC wrote late subtitle files.** It compressed the cuts but
ignored A's playback speed. The captions embedded in the VM video used
the correct clock. MCP-15 reproduced the error on the later Windows ZIP
at `e0134194` too.

| Cue | RC subtitle times in s | Corrected SRT and WebVTT in s | Embedded MP4 frames, end excluded |
| --- | --- | --- | --- |
| A, first phrase | 0.500–3.550 | 0.250–1.775 | 8–54 |
| A, second phrase | 7.100–10.430 | 3.550–5.215 | 107–157 |
| B before its cut | 12.500–15.000 | 6.500–9.000 | 195–270 |
| D, first phrase | 24.500–27.550 | 18.500–21.550 | 555–647 |
| D, second phrase | 31.100–34.430 | 25.100–28.430 | 753–853 |

Both VM exports were 584 × 360 at 30 fps, with 1,050 frames. The
source counters jumped from B and C at 2.96 s to 5 s at the two joins.
The duplicate started at output time 18 s, and E at 30 s. To measure
caption visibility we decoded the images with and without captions as
grayscale and compared the 304 × 28 area starting at (140, 332) in
each pair. Mean absolute differences above 5, 8 and 10 on a 0–255
scale all produced the same five intervals. Each boundary is the first
frame at or after the corrected subtitle time.

The new core test initially reproduced the problem. It now passes for
both the native speed range and a legacy project with a second 0.5×
interval inside a cue. All 55 core tests passed. The two corrected local
Windows commands passed 15/15 stdio scenarios in 23.54 s. The HTTP run
produced the five corrected cues above without modifying the project.

| File | SHA-256 |
| --- | --- |
| VM desktop with captions | `1d9353f39bccbe2b60dd63935e4afe700b4053728af4e35c66a725528e8bbc23` |
| VM desktop without captions | `f4c608f49612ca2c4062bb56cc13cfcc0e645c310357fbfacaf13a746e190f2a` |
| Corrected SRT | `8031ebe4c667f0849213923c85c40f8dbd30b2f709523275704617c8bbfe14f3` |
| Corrected WebVTT | `00a76279341e889ec1cc4c3c268eb5dfa50b5165f9a3f64242c8acae93cd7198` |
| Windows MCP-15 harness | `1f81f396595ad31dd1b5d7f37da5f11e245d9f0efa65ef821706026dacd248b6` |

The correction is in [056f9e3e](https://github.com/getopenscreen/openscreen/commit/056f9e3eb748ff9a501e729f2fdccbfac715e1fe).
The six-crate Windows run passed 343 tests, including cases already counted
above. Three optional compositor and FFmpeg tests passed separately.
The 15-case stdio run included the local Whisper test. Clippy passed for
all six crates. The hardware camera test was excluded.

## Integration package db855c31 across all three platforms

Commit `db855c31e2b378cf02a50a62af91f0b00e990e10` was verified directly from its three GitHub
Actions artifacts with zero local rebuilds, `allowPaid=false`, and unchanged source
`.openscreen` SHA-256 digests.

| Platform | CI Run / Artifact | Package SHA-256 | MCP16 stdio + Whisper | Legacy `[120,180)` & `LegacyCut [45,105)` @ 30 fps |
| --- | --- | --- | --- | --- |
| Linux Vivo | `50241432611` / `17201574111` | `a64cea4cb08766326256878ba09615219dcc324be5a4810597583529b2fd1648` | **16/16 PASS** (13.20 s) | PASS (997 Hz `-15.40/-15.39 dBFS`, screen `-138.32/-141.27 dBFS`, exact SRT/VTT) |
| Windows 11 VM | `50241432575` / `17202424126` | `0f8e8be68b7a72dcff01efd5d0d11ec2c92d59b09a0f1a1e0ad8f1f1dcee09b2` | **16/16 PASS** (39.25 s) | PASS (997 Hz `-15.40/-15.39 dBFS`, screen `-140.37/-152.03 dBFS`, SRT/VTT identical to Linux) |
| Apple M1 | `50241432745` / `17202513947` | `a0aef62e3673682242607fe29e48294a7a1566b6c14c0d696598de6b8b2d88e7` | **16/16 PASS** (18.16 s) | PASS (Vision OCR 6/6 `"Ancienne"`, 997 Hz `-15.40/-15.39 dBFS`, screen `-136.71/-143.61 dBFS`) |

Paid cloud generation, live remote cancellation, and physical device capture remain outside
this offline packaged suite.
