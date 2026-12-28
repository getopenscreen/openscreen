<#
.SYNOPSIS
    Builds and packages the zero-Electron native Windows portable bundle.
.DESCRIPTION
    Compiles openscreen-win.exe, openscreen-cli.exe, and openscreen-mcp.exe in
    crates/ (--release by default), stages release/windows-native/ with the 18
    i18n locales from src/i18n/locales/ and required public/ assets (wallpapers,
    2D/3D cursor packs, bundled fonts, MediaPipe selfie-segmentation ONNX model,
    and click SFX WAVs matching scripts/package-windows-preview.mjs), runs strict
    Electron/Chromium absence checks, runs smoke verification against the staged
    binaries when -Smoke is set, and produces a portable .zip archive. Run
    npm run build:native:win and npm run fetch:ffmpeg first. Supply
    -SpeechRuntimeDir with a matching x64 Whisper and ONNX runtime for a build
    with local transcription.
#>
[CmdletBinding()]
param(
    [ValidateSet("release", "debug")]
    [string]$Profile = "release",
    [switch]$SkipBuild,
    [switch]$Smoke,
    [string]$SpeechRuntimeDir = "",
    [string]$OutputDir = "",
    [string]$ZipPath = ""
)

$ErrorActionPreference = "Stop"

$WinCrateDir = Split-Path -Parent $PSScriptRoot
$CratesDir = Split-Path -Parent $WinCrateDir
$RepoRoot = Split-Path -Parent $CratesDir

$StageDir = if ($OutputDir) {
    if ([System.IO.Path]::IsPathRooted($OutputDir)) { $OutputDir } else { Join-Path $RepoRoot $OutputDir }
} else {
    Join-Path $RepoRoot "release\windows-native"
}

$ArchivePath = if ($ZipPath) {
    if ([System.IO.Path]::IsPathRooted($ZipPath)) { $ZipPath } else { Join-Path $RepoRoot $ZipPath }
} else {
    Join-Path $RepoRoot "release\openscreen-windows-native-x64.zip"
}

$Apps = @("openscreen-win.exe", "openscreen-cli.exe", "openscreen-mcp.exe")
$RuntimeDir = Join-Path $RepoRoot "electron/native/bin/win32-x64"
$Runtime = @(
    "wgc-capture.exe", "cursor-sampler.exe", "ffmpeg-shared.exe",
    "avcodec-62.dll", "avdevice-62.dll", "avfilter-11.dll", "avformat-62.dll",
    "avutil-60.dll", "swresample-6.dll", "swscale-9.dll"
)
$Speech = @()
if ($SpeechRuntimeDir) {
    $Speech = @(
        "whisper-stt-server.exe", "whisper.dll", "ggml.dll", "ggml-base.dll",
        "ggml-cpu.dll", "ggml-vulkan.dll", "vcomp140.dll", "onnxruntime.dll"
    )
}
$Binaries = $Apps + $Runtime + $Speech
$ExpectedLocales = @(
    "ar", "cs", "de", "en", "es", "fa", "fr", "it",
    "ja-JP", "ko-KR", "nl", "pl", "pt-BR", "ru", "tr", "vi", "zh-CN", "zh-TW"
)
$BundledFonts = @("Caveat", "IBMPlexMono", "Inter", "Lora", "Oswald", "Vazirmatn")
$CursorThemes = @(
    "default", "glass-lens", "pixel-candy", "pop-coral",
    "prism-glow", "star-sprout", "studio-ink"
)
$DefaultExtraCursorShapes = @(
    "app-starting", "closed-hand", "crosshair", "help", "move", "not-allowed",
    "open-hand", "resize-ew", "resize-nesw", "resize-ns", "resize-nwse",
    "text", "up-arrow", "wait"
)
$PublicAssetMappings = @()
for ($i = 1; $i -le 18; $i++) {
    $PublicAssetMappings += [ordered]@{ Rel = "public/wallpapers/wallpaper$i.jpg"; Src = Join-Path $RepoRoot "public\wallpapers\wallpaper$i.jpg" }
    $PublicAssetMappings += [ordered]@{ Rel = "public/wallpapers/thumbs/wallpaper$i.jpg"; Src = Join-Path $RepoRoot "public\wallpapers\thumbs\wallpaper$i.jpg" }
}
foreach ($font in $BundledFonts) {
    foreach ($suffix in @("Regular.ttf", "Bold.ttf", "OFL.txt")) {
        $PublicAssetMappings += [ordered]@{ Rel = "public/fonts/$font-$suffix"; Src = Join-Path $RepoRoot "public\fonts\$font-$suffix" }
    }
}
$GeistOflSrc = Join-Path $RepoRoot "src\assets\fonts\OFL.txt"
if (Test-Path -LiteralPath $GeistOflSrc -PathType Leaf) {
    $PublicAssetMappings += [ordered]@{ Rel = "public/fonts/Geist-OFL.txt"; Src = $GeistOflSrc }
}
foreach ($theme in $CursorThemes) {
    $PublicAssetMappings += [ordered]@{ Rel = "public/cursors/$theme/arrow.png"; Src = Join-Path $RepoRoot "public\cursors\$theme\arrow.png" }
    $PublicAssetMappings += [ordered]@{ Rel = "public/cursors/$theme/pointer.png"; Src = Join-Path $RepoRoot "public\cursors\$theme\pointer.png" }
}
foreach ($shape in $DefaultExtraCursorShapes) {
    $PublicAssetMappings += [ordered]@{ Rel = "public/cursors/default/$shape.png"; Src = Join-Path $RepoRoot "public\cursors\default\$shape.png" }
}
$PublicAssetMappings += [ordered]@{ Rel = "public/cursors/touch/disk.png"; Src = Join-Path $RepoRoot "public\cursors\touch\disk.png" }
$PublicAssetMappings += [ordered]@{
    Rel = "public/mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx"
    Src = Join-Path $RepoRoot "public\mediapipe\selfie_segmentation\pp_humansegv2_lite_320x192.onnx"
}
$PublicAssetMappings += [ordered]@{
    Rel = "public/mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx"
    Src = Join-Path $RepoRoot "public\mediapipe\selfie_segmentation\selfie_segmentation_landscape.onnx"
}
$PublicAssetMappings += [ordered]@{ Rel = "public/sounds/click-down.wav"; Src = Join-Path $RepoRoot "public\sounds\click-down.wav" }
$PublicAssetMappings += [ordered]@{ Rel = "public/sounds/click-up.wav"; Src = Join-Path $RepoRoot "public\sounds\click-up.wav" }

if (-not $SkipBuild) {
    Write-Host "[package-windows-native] Building ($Profile): openscreen-win, openscreen-cli, openscreen-mcp"
    Push-Location $CratesDir
    try {
        $cargoArgs = @("build", "--locked", "-p", "openscreen-win", "-p", "openscreen-cli",
            "-p", "openscreen-mcp", "--features", "openscreen-win/compositor-bridge")
        if ($Profile -eq "release") {
            $cargoArgs += "--release"
        }
        & cargo @cargoArgs
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

$CargoTargetRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $CratesDir "target" }
$TargetDir = Join-Path $CargoTargetRoot $Profile
if (-not (Test-Path $TargetDir)) {
    throw "Cargo target directory not found: $TargetDir"
}

$Sources = @{}
foreach ($bin in $Binaries) {
    $dir = if ($Runtime -contains $bin) { $RuntimeDir }
           elseif ($Speech -contains $bin) { $SpeechRuntimeDir }
           else { $TargetDir }
    $src = Join-Path $dir $bin
    if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
        throw "Missing $src. Run npm run build:native:win and npm run fetch:ffmpeg and check the speech runtime if selected."
    }
    $Sources[$bin] = $src
}
foreach ($asset in $PublicAssetMappings) {
    if (-not (Test-Path -LiteralPath $asset.Src -PathType Leaf)) {
        throw "Missing required public asset '$($asset.Rel)': $($asset.Src)"
    }
}

if (Test-Path -LiteralPath $StageDir) {
    if ($OutputDir -or -not (Test-Path -LiteralPath (Join-Path $StageDir "bundle-manifest.json"))) {
        throw "Choose a new output directory. Refusing to overwrite $StageDir"
    }
    Remove-Item -LiteralPath $StageDir -Recurse -Force
}
New-Item -ItemType Directory -Path $StageDir | Out-Null
foreach ($bin in $Binaries) {
    Copy-Item -LiteralPath $Sources[$bin] -Destination (Join-Path $StageDir $bin)
}

$SourceLocales = Join-Path $RepoRoot "src\i18n\locales"
if (-not (Test-Path $SourceLocales)) {
    throw "Source locales directory not found: $SourceLocales"
}
$StagedLocales = Join-Path $StageDir "locales"
Copy-Item -Path $SourceLocales -Destination $StagedLocales -Recurse -Force

foreach ($loc in $ExpectedLocales) {
    $locDir = Join-Path $StagedLocales $loc
    if (-not (Test-Path $locDir)) {
        throw "Missing expected locale directory in bundle: $locDir"
    }
}

foreach ($asset in $PublicAssetMappings) {
    $destPath = Join-Path $StageDir ($asset.Rel.Replace('/', '\'))
    $destDir = Split-Path -Parent $destPath
    if (-not (Test-Path -LiteralPath $destDir)) {
        New-Item -ItemType Directory -Force -Path $destDir | Out-Null
    }
    Copy-Item -LiteralPath $asset.Src -Destination $destPath -Force
}

$LicenseSrc = Join-Path $RepoRoot "LICENSE"
if (Test-Path $LicenseSrc) {
    Copy-Item -Path $LicenseSrc -Destination (Join-Path $StageDir "LICENSE") -Force
}

# Explicit check: zero Electron / Chromium / Node runtime artifacts in staged bundle
$ForbiddenNames = @(
    "electron.exe",
    "libcef.dll",
    "ffmpeg.dll",
    "icudtl.dat",
    "node.dll",
    "v8_context_snapshot.bin",
    "snapshot_blob.bin",
    "resources.pak",
    "chrome_100_percent.pak",
    "chrome_200_percent.pak",
    "libEGL.dll",
    "libGLESv2.dll"
)

$StagedFiles = Get-ChildItem -Path $StageDir -Recurse -File
foreach ($file in $StagedFiles) {
    $lower = $file.Name.ToLowerInvariant()
    if ($ForbiddenNames -contains $lower -or $lower -like "*libcef*" -or $lower -like "electron*") {
        throw "Forbidden Electron/Chromium artifact detected in native bundle: $($file.FullName)"
    }
}

$ManifestItems = @()
foreach ($bin in $Binaries) {
    $p = Join-Path $StageDir $bin
    $info = Get-Item $p
    $hash = (Get-FileHash -Path $p -Algorithm SHA256).Hash.ToLowerInvariant()
    $ManifestItems += [ordered]@{
        name = $bin
        bytes = $info.Length
        sha256 = $hash
    }
}

$Manifest = [ordered]@{
    schema = "openscreen-windows-native-bundle/v1"
    profile = $Profile
    electronFree = $true
    speechRuntime = [bool]$SpeechRuntimeDir
    localesCount = $ExpectedLocales.Count
    publicAssetsCount = $PublicAssetMappings.Count
    binaries = $ManifestItems
}
$Manifest | ConvertTo-Json -Depth 4 | Set-Content -Path (Join-Path $StageDir "bundle-manifest.json") -Encoding UTF8

if ($Smoke) {
    & (Join-Path $StageDir "ffmpeg-shared.exe") -version | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "Bundled FFmpeg failed to start" }
    Write-Host "[package-windows-native] Running smoke checks on staged portable binaries..."
    $winExe = Join-Path $StageDir "openscreen-win.exe"
    $smokeJson = & $winExe --smoke-offscreen --locales-dir $StagedLocales --locale ar
    if ($LASTEXITCODE -ne 0) {
        throw "Staged openscreen-win.exe --smoke-offscreen failed with exit code $LASTEXITCODE"
    }
    $parsed = $smokeJson | ConvertFrom-Json
    if (-not $parsed.zeroCopyValid -or $parsed.locale -ne "ar" -or [int]$parsed.localeStringsCount -le 0) {
        throw "Unexpected smoke output from staged openscreen-win.exe: $smokeJson"
    }

    $cliExe = Join-Path $StageDir "openscreen-cli.exe"
    & $cliExe eval | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "Staged openscreen-cli.exe eval failed with exit code $LASTEXITCODE"
    }

    $mcpExe = Join-Path $StageDir "openscreen-mcp.exe"
    & $mcpExe --help | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "Staged openscreen-mcp.exe --help failed with exit code $LASTEXITCODE"
    }
    Write-Host "[package-windows-native] Smoke passed: zeroCopyValid=$($parsed.zeroCopyValid) locale=$($parsed.locale) localeStringsCount=$($parsed.localeStringsCount)"
}

$ArchiveParent = Split-Path -Parent $ArchivePath
if (-not (Test-Path $ArchiveParent)) {
    New-Item -ItemType Directory -Force -Path $ArchiveParent | Out-Null
}
if (Test-Path $ArchivePath) {
    Remove-Item -Force $ArchivePath
}
Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $ArchivePath -CompressionLevel Optimal

# Re-verify inside the zip archive via ZipFile enumeration (no Electron/Chromium entries, all binaries present)
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [System.IO.Compression.ZipFile]::OpenRead($ArchivePath)
try {
    $entries = @($zip.Entries | ForEach-Object { $_.FullName.Replace('\', '/') })
    foreach ($bin in $Binaries) {
        if (-not ($entries -contains $bin)) {
            throw "Zip archive missing required binary '$bin': $ArchivePath"
        }
    }
    foreach ($asset in $PublicAssetMappings) {
        if (-not ($entries -contains $asset.Rel)) {
            throw "Zip archive missing required public asset '$($asset.Rel)': $ArchivePath"
        }
    }
    foreach ($entry in $entries) {
        $leaf = [System.IO.Path]::GetFileName($entry).ToLowerInvariant()
        if (-not $leaf) { continue }
        if ($ForbiddenNames -contains $leaf -or $leaf -like "*libcef*" -or $leaf -like "electron*") {
            throw "Forbidden Electron/Chromium artifact found inside zip archive: $entry"
        }
    }
} finally {
    $zip.Dispose()
}

$zipBytes = (Get-Item $ArchivePath).Length
Write-Host "[package-windows-native] OK: staged $StageDir and zipped $ArchivePath ($zipBytes bytes)"
