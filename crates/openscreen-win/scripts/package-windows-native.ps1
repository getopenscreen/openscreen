<#
.SYNOPSIS
    Builds and packages the zero-Electron native Windows portable bundle.
.DESCRIPTION
    Compiles openscreen-win.exe, openscreen-cli.exe, and openscreen-mcp.exe in
    crates/ (--release by default), stages release/windows-native/ with the 18
    i18n locales from src/i18n/locales/, runs strict Electron/Chromium absence
    checks, runs smoke verification against the staged binaries when -Smoke is
    set, and produces a portable .zip archive.
#>
[CmdletBinding()]
param(
    [ValidateSet("release", "debug")]
    [string]$Profile = "release",
    [switch]$SkipBuild,
    [switch]$Smoke,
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

$Binaries = @("openscreen-win.exe", "openscreen-cli.exe", "openscreen-mcp.exe")
$ExpectedLocales = @(
    "ar", "cs", "de", "en", "es", "fa", "fr", "it",
    "ja-JP", "ko-KR", "nl", "pl", "pt-BR", "ru", "tr", "vi", "zh-CN", "zh-TW"
)

if (-not $SkipBuild) {
    Write-Host "[package-windows-native] Building ($Profile): openscreen-win, openscreen-cli, openscreen-mcp"
    Push-Location $CratesDir
    try {
        $cargoArgs = @("build", "-p", "openscreen-win", "-p", "openscreen-cli", "-p", "openscreen-mcp")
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

$TargetDir = Join-Path $CratesDir "target\$Profile"
if (-not (Test-Path $TargetDir)) {
    throw "Cargo target directory not found: $TargetDir"
}

if (Test-Path $StageDir) {
    Remove-Item -Recurse -Force $StageDir
}
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

foreach ($bin in $Binaries) {
    $src = Join-Path $TargetDir $bin
    if (-not (Test-Path $src)) {
        throw "Expected native binary missing: $src"
    }
    Copy-Item -Path $src -Destination (Join-Path $StageDir $bin) -Force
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
    localesCount = $ExpectedLocales.Count
    binaries = $ManifestItems
}
$Manifest | ConvertTo-Json -Depth 4 | Set-Content -Path (Join-Path $StageDir "bundle-manifest.json") -Encoding UTF8

if ($Smoke) {
    Write-Host "[package-windows-native] Running smoke checks on staged portable binaries..."
    $winExe = Join-Path $StageDir "openscreen-win.exe"
    $smokeJson = & $winExe --smoke-offscreen --locale ar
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
