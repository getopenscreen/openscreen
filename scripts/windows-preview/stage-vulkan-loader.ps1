# ggml-vulkan.dll imports the loader even on CPU-only Windows installations.
# Stage only the x64 loader and its notices. No installer or registry changes.
param(
    [string] $Destination = (Join-Path $PSScriptRoot "../../electron/native/bin/win32-x64")
)
$ErrorActionPreference = 'Stop'
$version = '1.4.370.0'
$name = "VulkanRT-X64-$version-Components"
$expected = 'c6da9e9a9cd77302e93fa4d1c5e1bbe7587abad80108d5dbebebe0d9ee9dd82f'
$archive = New-TemporaryFile
try {
    Invoke-WebRequest "https://sdk.lunarg.com/sdk/download/$version/windows/$name.zip" -OutFile $archive.FullName
    if ((Get-FileHash -LiteralPath $archive.FullName -Algorithm SHA256).Hash -ne $expected) {
        throw 'Vulkan runtime archive checksum mismatch'
    }
    $folder = New-Item -ItemType Directory -Force -Path $Destination
    $zip = [IO.Compression.ZipFile]::OpenRead($archive.FullName)
    try {
        foreach ($item in 'x64/vulkan-1.dll', 'VulkanRT-License.txt') {
            $entry = $zip.GetEntry("$name/$item")
            if (!$entry) { throw "Missing runtime file $item" }
            $output = Join-Path $folder.FullName $entry.Name
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $output, $true)
        }
    } finally {
        $zip.Dispose()
    }
} finally {
    Remove-Item -LiteralPath $archive.FullName
}
