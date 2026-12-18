# Invoked by package-windows-preview.mjs. Only the manifest's allowlist goes into the ZIP.
param(
    [Parameter(Mandatory)][string]$Inputs,
    [Parameter(Mandatory)][string]$Archive,
    [Parameter(Mandatory)][string]$Extract
)
$ErrorActionPreference = 'Stop'
$paths = Get-Content -Raw -LiteralPath $Inputs | ConvertFrom-Json -AsHashtable
$manifest = Get-Content -Raw -LiteralPath $paths['bundle-manifest.json'] | ConvertFrom-Json
$info = [Diagnostics.FileVersionInfo]::GetVersionInfo($paths['openscreen-win.exe'])
if (-not $manifest.testOnly -and ($info.ProductVersion -cne $manifest.version -or -not $info.IsPreRelease)) {
    throw "Expected a pre-release binary for $($manifest.version). Found $($info.ProductVersion)."
}

$zip = [IO.Compression.ZipFile]::Open($Archive, [IO.Compression.ZipArchiveMode]::Create)
try {
    foreach ($name in @('bundle-manifest.json') + $manifest.files.name) {
        $entry = $zip.CreateEntry($name, [IO.Compression.CompressionLevel]::Optimal)
        # ZIP stores wall time. None of the input file timestamps should affect the archive.
        $entry.LastWriteTime = [DateTimeOffset]::new(2000, 1, 1, 0, 0, 0, [TimeSpan]::Zero)
        $entry.ExternalAttributes = 0
        $stream = $entry.Open()
        try {
            $source = [IO.File]::OpenRead($paths[$name])
            try { $source.CopyTo($stream) } finally { $source.Dispose() }
        } finally {
            $stream.Dispose()
        }
    }
} finally {
    $zip.Dispose()
}

[IO.Compression.ZipFile]::ExtractToDirectory($Archive, $Extract)
Write-Output "Extracted $($manifest.files.Count + 1) files. Windows product version $($info.ProductVersion)."
