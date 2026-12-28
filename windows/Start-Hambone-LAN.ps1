# Optional private-LAN HTTPS launcher. No firewall, trust-store, or router changes.
$ErrorActionPreference = 'Stop'
trap {
    Write-Host ("Private LAN startup failed: " + $_.Exception.Message) -ForegroundColor Red
    exit 1
}
$exe = Join-Path $PSScriptRoot 'hambone-media-server.exe'
$data = Join-Path $env:LOCALAPPDATA 'HamboneMediaServer'
$config = Join-Path $data 'launcher.json'
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
    throw 'Extract the full Hambone Windows package first.'
}
if (-not (Test-Path -LiteralPath $config -PathType Leaf)) {
    throw 'Run hambone-media-tray.exe and complete local setup first, then exit the tray.'
}
if (Get-Process -Name 'hambone-media-tray','hambone-media-server' -ErrorAction SilentlyContinue) {
    throw 'Exit the Hambone tray and stop any independent Hambone server first. This launcher will not stop them for you.'
}
$settings = Get-Content -LiteralPath $config -Raw -Encoding UTF8 | ConvertFrom-Json
Write-Host 'Private LAN only. The iPhone and PC should be on your trusted home network.'
Write-Host 'Your available IPv4 addresses:'
Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue |
    Where-Object { $_.AddressState -eq 'Preferred' -and $_.IPAddress -ne '127.0.0.1' } |
    Select-Object InterfaceAlias,IPAddress | Format-Table -AutoSize
$address = Read-Host 'Enter the PC private IPv4 address you want the phone to use'
$parsed = $null
if (-not [System.Net.IPAddress]::TryParse($address,[ref]$parsed) -or
    $parsed.AddressFamily -ne [System.Net.Sockets.AddressFamily]::InterNetwork -or
    $parsed.ToString() -ne $address) {
    throw 'Enter an exact IPv4 address such as 192.168.1.50.'
}
$parts = $parsed.GetAddressBytes()
$private = ($parts[0] -eq 10) -or ($parts[0] -eq 172 -and $parts[1] -ge 16 -and $parts[1] -le 31) -or ($parts[0] -eq 192 -and $parts[1] -eq 168)
if (-not $private) { throw 'Only private home-network IPv4 addresses are accepted here.' }
if (-not (Get-NetIPAddress -AddressFamily IPv4 -IPAddress $address -ErrorAction SilentlyContinue)) {
    throw 'This address is not assigned to this PC.'
}
$port = Read-Host 'HTTPS port [8443]'
if (-not $port) { $port = '8443' }
if ($port -notmatch '^\d{1,5}$' -or [int]$port -lt 1 -or [int]$port -gt 65535) { throw 'Invalid port.' }
$certDir = Join-Path (Join-Path $data 'lan-certificates') $address
if (-not (Test-Path -LiteralPath $certDir)) {
    & $exe --data-dir $data lan-cert --ip $address --output $certDir
    if ($LASTEXITCODE -ne 0) { throw 'Certificate generation failed.' }
}
foreach ($name in 'hambone-root.cer','server-chain.pem','server-key.pem') {
    if (-not (Test-Path -LiteralPath (Join-Path $certDir $name) -PathType Leaf)) {
        throw 'Incomplete certificate directory. Move it aside and rerun to generate a fresh set; never overwrite a trusted private key.'
    }
}
$publicCert = Join-Path $certDir 'hambone-root.cer'
$certificate = Join-Path $certDir 'server-chain.pem'
$key = Join-Path $certDir 'server-key.pem'
Write-Host ''
Write-Host 'Transfer ONLY this public certificate to your own iPhone:'
Write-Host $publicCert
Write-Host 'SHA256:'
Get-FileHash -LiteralPath $publicCert -Algorithm SHA256 | Select-Object -ExpandProperty Hash
Write-Host 'Install the certificate on your iPhone, then enable full trust in Settings > General > About > Certificate Trust Settings.'
Write-Host 'Do not transfer server-key.pem or install certificates from strangers.'
Write-Host "Open https://${address}:${port}/client/ in Safari after enabling trust, then Share > Add to Home Screen."
Write-Host 'Allow Windows firewall access only to the trusted private network if needed; no router port forwarding.'
Write-Host 'Ctrl+C stops this server. Exit the LAN launcher before restarting the regular tray.'
$serverArgs = @('--data-dir',$data,'serve','--media-root',[string]$settings.media,
    '--bind',$address,'--port',$port,'--host',$address,'--tls-cert',$certificate,'--tls-key',$key)
if ($settings.ffmpeg) { $serverArgs += @('--ffmpeg',[string]$settings.ffmpeg) }
if ($settings.ffprobe) { $serverArgs += @('--ffprobe',[string]$settings.ffprobe) }
if ($settings.encoder) { $serverArgs += @('--encoder',[string]$settings.encoder) }
if ($settings.scanInterval) { $serverArgs += @('--scan-interval-minutes',[string]$settings.scanInterval) }
& $exe @serverArgs
if ($LASTEXITCODE -ne 0) { throw 'Server did not start. Confirm the selected IP and port are available.' }
