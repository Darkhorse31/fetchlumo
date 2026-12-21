# Download yt-dlp and ffmpeg essentials for Windows x64 bundling.
param([string]$Destination = (Join-Path $PSScriptRoot "..\apps\desktop\src-tauri"))

$ErrorActionPreference = "Stop"
$ProgressPreference = 'SilentlyContinue'
$Dest = [System.IO.Path]::GetFullPath($Destination)
[System.IO.Directory]::CreateDirectory($Dest) | Out-Null
$StageId = [Guid]::NewGuid().ToString('N')

function Get-Sha256([string]$File) {
    if (Test-Path -LiteralPath $File -PathType Leaf) {
        return (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash.ToLowerInvariant()
    }
}

# Pin the Windows sidecar that fixes YouTube's player challenge regression.
# Never preserve a stale yt-dlp.exe merely because a previous build left it here.
$SidecarLock = Get-Content (Join-Path $PSScriptRoot 'video-sidecars.lock.json') -Raw | ConvertFrom-Json
$YtVersion = [string]$SidecarLock.ytDlp.version
$YtSha256 = ([string]$SidecarLock.ytDlp.windowsX64Sha256).ToLowerInvariant()
$YtUrl = "https://github.com/yt-dlp/yt-dlp/releases/download/$YtVersion/yt-dlp.exe"
$FfPin = $SidecarLock.ffmpeg
foreach ($digest in @($YtSha256, $FfPin.windowsX64ArchiveSha256, $FfPin.windowsX64Sha256)) {
    if ($digest -notmatch '^[0-9a-fA-F]{64}$') { throw 'The video sidecar lock has an invalid SHA-256' }
}

# Ship the existing build runtime so YouTube works on PCs without Node on PATH.
# The official yt-dlp.exe already contains the EJS challenge scripts.
$NodeCommand = Get-Command node.exe -ErrorAction Stop
$NodeVersion = (& $NodeCommand.Source --version).Trim().TrimStart('v')
if ([version]$NodeVersion -lt [version]'22.0.0') { throw 'YouTube sidecars require Node 22 or newer in the build environment.' }
Copy-Item -LiteralPath $NodeCommand.Source -Destination (Join-Path $Dest 'node.exe') -Force
Invoke-WebRequest -UseBasicParsing -TimeoutSec 120 -Uri "https://raw.githubusercontent.com/nodejs/node/v$NodeVersion/LICENSE" -OutFile (Join-Path $Dest 'node-LICENSE.txt')

$Yt = Join-Path $Dest "yt-dlp.exe"
$YtStage = Join-Path $Dest ".yt-dlp-$StageId.exe"
if ((Get-Sha256 $Yt) -ne $YtSha256) {
    try {
        Invoke-WebRequest -UseBasicParsing -TimeoutSec 180 -Uri $YtUrl -OutFile $YtStage
        $DownloadedYtSha256 = Get-Sha256 $YtStage
        if ($DownloadedYtSha256 -ne $YtSha256) {
            throw "yt-dlp $YtVersion SHA-256 mismatch: $DownloadedYtSha256"
        }
        $DownloadedYtVersion = (& $YtStage --version 2>$null | Select-Object -First 1).Trim()
        if ($DownloadedYtVersion -ne $YtVersion) {
            throw "Expected yt-dlp $YtVersion, received $DownloadedYtVersion"
        }
        Move-Item -LiteralPath $YtStage -Destination $Yt -Force
        Write-Host "Installed verified yt-dlp $YtVersion ($YtSha256)"
    } finally {
        if (Test-Path -LiteralPath $YtStage -PathType Leaf) {
            Remove-Item -LiteralPath $YtStage -Force
        }
    }
} else {
    Write-Host "Verified existing yt-dlp $YtVersion ($YtSha256)"
}

$Ff = Join-Path $Dest "ffmpeg.exe"
if ((Get-Sha256 $Ff) -ne $FfPin.windowsX64Sha256) {
    $FfZip = Join-Path $Dest ".ffmpeg-$StageId.zip"
    $FfStage = Join-Path $Dest ".ffmpeg-$StageId.exe"
    try {
        & curl.exe --disable --fail --silent --show-error --location --proto '=https' --proto-redir '=https' --max-time 180 --output $FfZip $FfPin.windowsX64ArchiveUrl
        if ($LASTEXITCODE -ne 0) { throw "FFmpeg archive download failed with curl exit code $LASTEXITCODE" }
        if ((Get-Sha256 $FfZip) -ne $FfPin.windowsX64ArchiveSha256) {
            throw "FFmpeg archive does not match the locked SHA-256"
        }
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $archive = [System.IO.Compression.ZipFile]::OpenRead($FfZip)
        try {
            $entry = $archive.GetEntry($FfPin.windowsX64ArchiveEntry)
            if ($null -eq $entry) { throw 'Locked FFmpeg executable is missing from the archive' }
            [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $FfStage, $false)
        } finally {
            $archive.Dispose()
        }
        if ((Get-Sha256 $FfStage) -ne $FfPin.windowsX64Sha256) {
            throw "FFmpeg executable does not match the locked SHA-256"
        }
        Move-Item -LiteralPath $FfStage -Destination $Ff -Force
        Write-Host "Installed verified FFmpeg $($FfPin.version) ($($FfPin.windowsX64Sha256))"
    } finally {
        foreach ($candidate in @($FfZip, $FfStage)) {
            if (Test-Path -LiteralPath $candidate -PathType Leaf) {
                Remove-Item -LiteralPath $candidate -Force
            }
        }
    }
} else {
    Write-Host "Verified existing FFmpeg $($FfPin.version) ($($FfPin.windowsX64Sha256))"
}
