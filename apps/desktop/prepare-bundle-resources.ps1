# Copy release binaries beside jyroxa-desktop for Tauri NSIS resources.
$ErrorActionPreference = "Stop"
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$targetRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repoRoot "target" }
if (-not [System.IO.Path]::IsPathRooted($targetRoot)) { $targetRoot = Join-Path $repoRoot $targetRoot }
$target = if ($env:JYROXA_VERIFIED_SIDECARS_DIR) { $env:JYROXA_VERIFIED_SIDECARS_DIR } else { Join-Path $targetRoot "release" }
$dest = Join-Path $PSScriptRoot "src-tauri"
$videoLock = Get-Content -LiteralPath (Join-Path $repoRoot 'scripts/video-sidecars.lock.json') -Raw | ConvertFrom-Json
$videoHashes = @{
    'yt-dlp.exe' = $videoLock.ytDlp.windowsX64Sha256
    'ffmpeg.exe' = $videoLock.ffmpeg.windowsX64Sha256
}

$map = @(
    @{ Name = "jyroxa-native-host.exe" },
    @{ Name = "jyroxa-browser-register.exe" },
    @{ Name = "jyroxa.exe" },
    @{ Name = "fetchlumo.exe" },
    @{ Name = "WebView2Loader.dll" },
    @{ Name = "yt-dlp.exe" },
    @{ Name = "ffmpeg.exe" }
)

foreach ($item in $map) {
    $src = Join-Path $target $item.Name
    if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
        throw "Missing required bundle resource $src — build and stage the release sidecars first."
    }
    if ($videoHashes.ContainsKey($item.Name) -and
        (Get-FileHash -LiteralPath $src -Algorithm SHA256).Hash -ne $videoHashes[$item.Name]) {
        throw "$($item.Name) does not match the locked SHA-256"
    }
}
foreach ($item in $map) {
    $src = Join-Path $target $item.Name
    Copy-Item -LiteralPath $src -Destination (Join-Path $dest $item.Name) -Force
    Write-Host "Staged $($item.Name) for bundle"
}
