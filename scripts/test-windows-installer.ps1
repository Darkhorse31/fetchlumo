# Exercise the real installers in a disposable GitHub-hosted Windows account.
param([Parameter(Mandatory)][string]$Installer)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'This test installs and removes applications in a disposable GitHub-hosted account.'
}
$Installer = (Resolve-Path -LiteralPath $Installer).Path
$Version = (Get-Content apps/desktop/src-tauri/tauri.conf.json -Raw | ConvertFrom-Json).version
$Old = Join-Path $env:RUNNER_TEMP 'Jyroxa_0.1.15_x64-setup.exe'
$OldSha = '1d6e6f21414268b65dbba45ae23f9ef0787f1af5e7b7c2cc58e6627b88f1a1de'
$Registry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Jyroxa'
$NewRegistry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Fetchlumo'
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$Profile = Join-Path $env:APPDATA 'com.jyroxa.app\jyroxa'
$DesktopFolder = [Environment]::GetFolderPath('Desktop')
$OldShortcut = Join-Path $DesktopFolder 'Jyroxa.lnk'
$NewShortcut = Join-Path $DesktopFolder 'Fetchlumo.lnk'

function Assert-That([bool]$Condition, [string]$Message) {
    if (!$Condition) { throw $Message }
}
function Invoke-Installer([string]$Path) {
    $process = Start-Process -FilePath $Path -ArgumentList '/S' -WindowStyle Hidden -PassThru -Wait
    Assert-That ($process.ExitCode -eq 0) "Installer returned $($process.ExitCode): $Path"
}
function Get-InstallPath {
    return (Get-ItemProperty -LiteralPath $Registry).InstallLocation.Trim('"')
}
function Assert-Registration([string]$Path) {
    foreach ($browser in @('Google\Chrome', 'Microsoft\Edge', 'Mozilla')) {
        $key = "HKCU:\Software\$browser\NativeMessagingHosts\com.jyroxa.browser"
        $manifest = (Get-Item -LiteralPath $key).GetValue('')
        Assert-That (Test-Path -LiteralPath $manifest -PathType Leaf) "Missing $browser native-host manifest"
        $hostInfo = Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json
        Assert-That ($hostInfo.name -eq 'com.jyroxa.browser') "Incorrect host name for $browser"
        Assert-That ($hostInfo.path -eq (Join-Path $Path 'jyroxa-native-host.exe')) "Incorrect host path for $browser"
    }
}
function Assert-LiveBridge([string]$Path) {
    $desktop = Join-Path $Path 'jyroxa-desktop.exe'
    $register = Join-Path $Path 'jyroxa-browser-register.exe'
    $app = Start-Process -FilePath $desktop -ArgumentList '--minimized' -WindowStyle Hidden -PassThru
    try {
        # The verify command deliberately disables native-host auto-launch.
        # Wait for the installed desktop to initialize its authenticated pipe.
        $verified = $false
        $deadline = (Get-Date).AddSeconds(45)
        do {
            $app.Refresh()
            Assert-That (!$app.HasExited) 'Installed Fetchlumo exited before native messaging became available'
            $probe = Start-Process -FilePath $register -ArgumentList @('verify', ('"' + $desktop + '"')) -WindowStyle Hidden -PassThru
            if (!$probe.WaitForExit(5000)) {
                $probe.Kill()
                $probe.WaitForExit()
                throw 'Installed native host did not respond to the framed ping'
            }
            $verified = $probe.ExitCode -eq 0
            if (!$verified) { Start-Sleep -Seconds 1 }
        } until ($verified -or (Get-Date) -ge $deadline)
        Assert-That $verified 'Installed native host framed ping failed'
        Write-Host 'Installed desktop and native host exchanged a framed ping'
    } finally {
        $app.Refresh()
        if (!$app.HasExited) {
            $app.Kill()
            $app.WaitForExit()
        }
    }
}
function Assert-Installed([string]$Path) {
    $entry = Get-ItemProperty -LiteralPath $Registry
    Assert-That ($entry.DisplayName -eq 'Fetchlumo') 'Incorrect display name'
    Assert-That ($entry.DisplayVersion -eq $Version) 'Incorrect installed version'
    Assert-That (!(Test-Path -LiteralPath $NewRegistry)) 'Duplicate uninstall identity'
    foreach ($name in @('jyroxa-desktop.exe','jyroxa.exe','fetchlumo.exe','jyroxa-native-host.exe','jyroxa-browser-register.exe','yt-dlp.exe','ffmpeg.exe','node.exe','node-LICENSE.txt','WebView2Loader.dll')) {
        Assert-That (Test-Path -LiteralPath (Join-Path $Path $name) -PathType Leaf) "Missing installed file $name"
    }
    foreach ($name in @('Fetchlumo-LICENSE.txt','ffmpeg-LICENSE.txt','ffmpeg-build-README.txt','yt-dlp-LICENSE.txt','yt-dlp-THIRD-PARTY-LICENSES.txt','THIRD-PARTY.md','FLUENT-ICONS-LICENSE.txt','tauri-template-LICENSE-MIT.md')) {
        Assert-That (Test-Path -LiteralPath (Join-Path $Path "licenses/$name") -PathType Leaf) "Missing installed license $name"
    }
    $newVersion = & (Join-Path $Path 'fetchlumo.exe') --version
    Assert-That ($LASTEXITCODE -eq 0 -and $newVersion -eq "fetchlumo $Version") 'Fetchlumo CLI version failed'
    $oldVersion = & (Join-Path $Path 'jyroxa.exe') --version
    Assert-That ($LASTEXITCODE -eq 0 -and $oldVersion -eq "jyroxa $Version") 'Legacy CLI version failed'
    Assert-That (Test-Path -LiteralPath $NewShortcut) 'Missing Fetchlumo desktop shortcut'
    $shell = New-Object -ComObject WScript.Shell
    Assert-That ($shell.CreateShortcut($NewShortcut).TargetPath -eq (Join-Path $Path 'jyroxa-desktop.exe')) 'Incorrect desktop shortcut target'
    Assert-Registration $Path
}

Invoke-WebRequest -Uri 'https://github.com/Darkhorse31/fetchlumo/releases/download/v0.1.15/Jyroxa_0.1.15_x64-setup.exe' -OutFile $Old -TimeoutSec 180
Assert-That ((Get-FileHash -LiteralPath $Old -Algorithm SHA256).Hash -eq $OldSha) 'Baseline installer checksum mismatch'
Invoke-Installer $Old
$OldPath = Get-InstallPath
Assert-That ((Get-ItemProperty -LiteralPath $Registry).DisplayVersion -eq '0.1.15') 'Baseline installation failed'
New-Item -ItemType Directory -Path $Profile -Force | Out-Null
$LegacyFiles = @{
    'queue.json' = '{"version":1,"items":[]}'
    'settings.json' = '{"auto_resume":false,"start_with_windows":true,"start_minimized":true}'
}
$Hash = @{}
foreach ($name in $LegacyFiles.Keys) {
    $file = Join-Path $Profile $name
    Set-Content -LiteralPath $file -Value $LegacyFiles[$name] -Encoding utf8
    $Hash[$name] = (Get-FileHash -LiteralPath $file).Hash
}
New-Item -Path $RunKey -Force | Out-Null
$Startup = '"' + (Join-Path $OldPath 'jyroxa-desktop.exe') + '" --minimized'
Set-ItemProperty -LiteralPath $RunKey -Name Jyroxa -Value $Startup

Invoke-Installer $Installer
$UpgradePath = Get-InstallPath
Assert-That ($UpgradePath -eq $OldPath) 'Upgrade changed installation directory'
Assert-Installed $UpgradePath
Assert-That ((Get-ItemProperty -LiteralPath $RunKey).Jyroxa -eq $Startup) 'Upgrade changed startup setting'
foreach ($name in $LegacyFiles.Keys) {
    Assert-That ((Get-FileHash -LiteralPath (Join-Path $Profile $name)).Hash -eq $Hash[$name]) "Upgrade changed $name"
}
Write-Host "Upgrade from v0.1.15 to $Version passed"

Invoke-Installer (Join-Path $UpgradePath 'uninstall.exe')
Assert-That (!(Test-Path -LiteralPath $Registry)) 'Uninstall registration remains'
Assert-That (!(Test-Path -LiteralPath $NewShortcut)) 'Fetchlumo shortcut remains'
Assert-That (!(Test-Path -LiteralPath $OldShortcut)) 'Legacy shortcut remains'
Assert-That ($null -eq (Get-ItemProperty -LiteralPath $RunKey -Name Jyroxa -ErrorAction SilentlyContinue)) 'Legacy startup entry remains'
foreach ($name in $LegacyFiles.Keys) {
    Assert-That ((Get-FileHash -LiteralPath (Join-Path $Profile $name)).Hash -eq $Hash[$name]) "Uninstall changed $name"
}
foreach ($browser in @('Google\Chrome', 'Microsoft\Edge', 'Mozilla')) {
    Assert-That (!(Test-Path -LiteralPath "HKCU:\Software\$browser\NativeMessagingHosts\com.jyroxa.browser")) "Uninstall left $browser host registration"
}
Write-Host 'Uninstall preserved the user profile and removed the registrations'

Invoke-Installer $Installer
$FreshPath = Get-InstallPath
Assert-Installed $FreshPath
Assert-LiveBridge $FreshPath
Write-Host 'Fresh branded install passed'
