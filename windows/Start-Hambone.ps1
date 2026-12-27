# Interactive, local-only launcher. It never modifies firewall/router settings.
$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot 'hambone-media-server.exe'
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw 'Extract the executable into the same folder as this script.' }
$data = Join-Path $env:LOCALAPPDATA 'HamboneMediaServer'
$config = Join-Path $data 'launcher.json'
New-Item -ItemType Directory -Path $data -Force | Out-Null
if (Test-Path -LiteralPath $config) {
    $settings = Get-Content -LiteralPath $config -Raw | ConvertFrom-Json
} else {
    $media = Read-Host 'Enter the full path to your primary media directory'
    if (-not (Test-Path -LiteralPath $media -PathType Container)) { throw 'Media directory does not exist.' }
    $media = (Resolve-Path -LiteralPath $media).Path
    $ffmpeg = Read-Host 'Optional absolute path to trusted ffmpeg.exe (Enter to skip)'
    $ffprobe = Read-Host 'Optional absolute path to trusted ffprobe.exe (Enter to skip)'
    $settings = [pscustomobject]@{ media = $media; ffmpeg = $ffmpeg; ffprobe = $ffprobe }
    $settings | ConvertTo-Json | Set-Content -LiteralPath $config -Encoding UTF8
}
& $exe --data-dir $data check-admin
if ($LASTEXITCODE -ne 0) {
    $username = Read-Host 'Create the first administrator username'
    & $exe --data-dir $data create-user --username $username --admin
    if ($LASTEXITCODE -ne 0) { throw 'Account creation did not complete.' }
}
$serverArgs = @('--data-dir',$data,'serve','--media-root',[string]$settings.media)
if ($settings.ffmpeg) { $serverArgs += @('--ffmpeg',[string]$settings.ffmpeg) }
if ($settings.ffprobe) { $serverArgs += @('--ffprobe',[string]$settings.ffprobe) }
Write-Host 'Open http://127.0.0.1:8096 on this PC. Ctrl+C stops the server.'
Write-Host 'Launcher settings are stored privately in LocalAppData. LAN is opt-in through the documented HTTPS command.'
& $exe @serverArgs
if ($LASTEXITCODE -ne 0) { throw 'Server did not start. See the message above; use the manual CLI instructions to recover or reset your password.' }
