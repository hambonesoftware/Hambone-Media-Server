param([switch]$ConfigureOnly)
# Interactive, local-only launcher. It never modifies firewall/router settings.
$ErrorActionPreference = 'Stop'
trap {
    Write-Host ('Setup or startup failed: ' + $_.Exception.Message) -ForegroundColor Red
    if ($ConfigureOnly) { [void](Read-Host 'Press Enter to close setup') }
    exit 1
}
$exe = Join-Path $PSScriptRoot 'hambone-media-server.exe'
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw 'Extract the executable into the same folder as this script.' }
$data = Join-Path $env:LOCALAPPDATA 'HamboneMediaServer'
$config = Join-Path $data 'launcher.json'
New-Item -ItemType Directory -Path $data -Force | Out-Null
if (Test-Path -LiteralPath $config) {
    $settings = Get-Content -LiteralPath $config -Raw -Encoding UTF8 | ConvertFrom-Json
} else {
    $media = Read-Host 'Enter the full path to your primary media directory'
    if (-not (Test-Path -LiteralPath $media -PathType Container)) { throw 'Media directory does not exist.' }
    $media = (Resolve-Path -LiteralPath $media).Path
    $ffmpeg = Read-Host 'Optional absolute path to trusted ffmpeg.exe (Enter to skip)'
    $ffprobe = Read-Host 'Optional absolute path to trusted ffprobe.exe (Enter to skip)'
    $encoder = 'cpu'
    if ($ffmpeg) {
        $choice = Read-Host 'Encoder cpu, nvenc (NVIDIA), qsv (Intel), amf (AMD) [cpu]'
        if ($choice) { $encoder = $choice.ToLowerInvariant() }
        if ($encoder -notin @('cpu','nvenc','qsv','amf')) { throw 'Unknown encoder choice.' }
    }
    $interval = Read-Host 'Optional auto-scan interval in minutes (0-1440) [0]'
    if (-not $interval) { $interval = '0' }
    if ($interval -notmatch '^\d{1,4}$' -or [int]$interval -gt 1440) { throw 'Invalid scan interval.' }
    $port = Read-Host 'Local loopback port [8096; choose another if occupied]'
    if (-not $port) { $port = '8096' }
    if ($port -notmatch '^\d{1,5}$' -or [int]$port -lt 1 -or [int]$port -gt 65535) { throw 'Invalid local port.' }
    $settings = [pscustomobject]@{ media = $media; ffmpeg = $ffmpeg; ffprobe = $ffprobe; encoder = $encoder; scanInterval = [int]$interval; port = [int]$port }
    $settings | ConvertTo-Json | Set-Content -LiteralPath $config -Encoding UTF8
}
& $exe --data-dir $data check-admin
if ($LASTEXITCODE -ne 0) {
    $username = Read-Host 'Create the first administrator username'
    & $exe --data-dir $data create-user --username $username --admin
    if ($LASTEXITCODE -ne 0) { throw 'Account creation did not complete.' }
}
if ($ConfigureOnly) { Write-Host 'Hambone setup saved.'; exit 0 }
$port = if ($null -eq $settings.port) { 8096 } else { [int]$settings.port }
if ($port -lt 1 -or $port -gt 65535) { throw 'Invalid configured port.' }
$serverArgs = @('--data-dir',$data,'serve','--media-root',[string]$settings.media,'--bind','127.0.0.1','--port',[string]$port)
if ($settings.ffmpeg) { $serverArgs += @('--ffmpeg',[string]$settings.ffmpeg) }
if ($settings.ffprobe) { $serverArgs += @('--ffprobe',[string]$settings.ffprobe) }
if ($settings.encoder) { $serverArgs += @('--encoder',[string]$settings.encoder) }
if ($settings.scanInterval) { $serverArgs += @('--scan-interval-minutes',[string]$settings.scanInterval) }
Write-Host "Open http://127.0.0.1:${port} on this PC. Ctrl+C stops the server."
Write-Host 'Launcher settings are stored privately in LocalAppData. LAN is opt-in through the documented HTTPS command.'
& $exe @serverArgs
if ($LASTEXITCODE -ne 0) { throw 'Server did not start. See the message above; use the manual CLI instructions to recover or reset your password.' }
