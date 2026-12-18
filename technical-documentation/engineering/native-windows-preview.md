# OpenScreen 3 Windows preview

This is a portable Windows x64 build for early testing. It has its own [release notes](native-windows-preview-notes.md) and a single GitHub **pre-release**. Leave the [stable release process](release-and-secrets.md), `package.json`, the Electron update feeds and the Store alone.

| Item | RC 1 |
| --- | --- |
| App, Cargo and Windows product version | `3.0.0-rc.1` |
| GitHub distribution tag | `0.0.0-native.3.0.0.rc.1` |
| Assets | `OpenScreen-3-Windows-x64.zip` and `OpenScreen-3-Windows-x64.zip.sha256` |

The tag has a specific job. [build.yml](../../.github/workflows/build.yml) watches `v*` tags. The [Electron RC update checker](../../electron/update-checker.ts) parses **every** recent release tag as SemVer and offers the highest version. A `native-…` tag breaks that check and a bare `3.0.0-rc.1` would offer native binaries to Electron testers. The `0.0.0-native.…` tag keeps both paths clear. Never dispatch `prerelease.yml`, `build.yml` or `promote.yml` for this preview.

## Cut the native candidate

`release/v3.0.0` freezes the integrated native revision. Follow the [release branch contract](release-and-secrets.md#release-branches-the-contract) for subsequent fixes. Use the annotated source tag `v3.0.0-rc.1` for the exact revision and `0.0.0-native.3.0.0.rc.1` for the draft GitHub pre-release on that same commit. Check both peeled refs. The Electron build workflow excludes native V3 candidate tags. A source tag by itself must never be published as an Electron update.

Run the three native workflows against the frozen tree. Each package includes the application, the CLI and the stdio MCP service. Compare the extracted build with the [desktop checklist](../testing/manual-e2e-checklist.md) and [Transcript cases](../testing/transcript-v3.md) before publication. Keep the candidate in draft if any release checks remain unresolved.

## Package locally

Use a Windows x64 checkout of the exact native revision with PowerShell 7, Node, Rust MSVC, LLVM and Visual Studio C++ with its [redistributable files](https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files). From a fresh checkout, prepare the inputs with the repository's existing scripts. Run the Whisper staging line in Git Bash with access to the matching CI artifact.

```powershell
npm run fetch:ffmpeg
npm run build:native:win
npm run fetch:onnxruntime
npm run stage:vcomp -- --arch=x64
./scripts/windows-preview/stage-vulkan-loader.ps1
bash scripts/stage-whisper-stt.sh win32-x64
```

Build from `crates` so Cargo loads its local configuration. In a separate PowerShell session, keep the static CRT flag while remapping the build profile.

```powershell
Set-Location crates
cargo fetch --locked --target x86_64-pc-windows-msvc
$env:CARGO_ENCODED_RUSTFLAGS = @(
    '-C', 'target-feature=+crt-static',
    "--remap-path-prefix=$env:USERPROFILE=build",
    '-C', 'link-arg=/PDBALTPATH:%_PDB%'
) -join [char]31
cargo build --locked --release -p openscreen-win -p openscreen-cli --features openscreen-win/compositor-bridge,openscreen-cli/compositor-bridge
```

From the repository root, package the existing executable. Use a fresh output directory for each run.

```powershell
$tag = '0.0.0-native.3.0.0.rc.1'
$out = "release/$tag"
node scripts/package-windows-preview.mjs --output $out --license-cache "$env:TEMP/openscreen-preview-licences"
```

- The default runtime directory is `electron/native/bin/win32-x64`. If Whisper, its ggml DLLs and ONNX Runtime are already staged together elsewhere, pass `--runtime <directory>`. Confirm their provenance against the helper sources and ONNX pin. The capture helpers always come from the normal Windows build output. FFmpeg comes from the shared SDK.
- The [packager](../../scripts/package-windows-preview.mjs) reads locked Cargo metadata offline. Run the fetch above even if both executables have already built. The licence inventory resolves the full Windows workspace, which includes crates outside those two builds. On the first run it fetches [pinned licence texts](../../scripts/windows-preview/licenses.mjs), verifies SHA-256 and caches them for offline reuse. Check path warnings and the [third-party notices](../../scripts/windows-preview/NOTICES.md) before distribution.
- The ZIP has a fixed order and timestamps. Identical inputs and tool versions should give the same checksum. The script re-extracts it, checks every hash, x64 imports and redistributables, exercises FFmpeg and the Whisper loader, and starts the editor offscreen in French and Arabic under a temporary profile. It never uploads anything. For rehearsal only, `--test-exe <file>` accepts an old binary and produces a `.TEST-ONLY.zip` with no tag.
- Test the final extracted build on a clean Windows desktop, including capture, microphone, transcription, transcript edits, save/reopen and export. Record coverage and skips in the [manual checklist](../testing/manual-e2e-checklist.md). A packaging check alone does not test devices or model inference.

## Prepare a draft and publish separately

1. After approval, create the **distribution tag above** on the exact reviewed native commit in `getopenscreen/openscreen`. Verify its SHA against the build. Do not tag an unrelated branch tip or an uncommitted build. With the tag already on GitHub, [create a draft](https://cli.github.com/manual/gh_release_create) containing exactly the checked pair.

```powershell
$repo = 'getopenscreen/openscreen'
$zip = "$out/OpenScreen-3-Windows-x64.zip"
gh release create $tag $zip "$zip.sha256" --repo $repo --verify-tag --draft --prerelease --latest=false --title "OpenScreen 3.0.0-rc.1" --notes-file technical-documentation/engineering/native-windows-preview-notes.md
gh release view $tag --repo $repo --json tagName,isDraft,isPrerelease,assets
```

2. Confirm both flags are true. Download the draft assets to a fresh folder and match their hashes to the local copies. Resolve any issue while it remains a draft. Publishing freezes the tag and assets. The [published event](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#release) also starts [announce-release.yml](../../.github/workflows/announce-release.yml). Confirm the `release` environment still requires review. Leave the Discord job unapproved or reject it unless an announcement has been authorized.
3. Only after publication is authorized, [publish the draft](https://cli.github.com/manual/gh_release_edit) with `gh release edit $tag --repo $repo --draft=false --prerelease --latest=false`. Verify the stable latest release is unchanged. Check the public ZIP and checksum at `https://github.com/getopenscreen/openscreen/releases/download/0.0.0-native.3.0.0.rc.1/` followed by each filename. Rebuild the dedicated website page once those assets are public.
4. For another build increment the RC number in Cargo, the notes, the tag and the website's [`NATIVE_PREVIEW_NUMBER`](../../website/src/lib/native-preview.ts). Keep the asset names fixed. Never overwrite published assets or promote this preview as an Electron RC.
