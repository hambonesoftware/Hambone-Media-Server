Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Get-HamboneBaseUrl {
    [CmdletBinding()]
    param([ValidateRange(1,65535)][int]$Port=8096, [string]$BasePath='')
    if ($BasePath -and $BasePath -notmatch '^(/[A-Za-z0-9_-]+)+\z') {
        throw 'BasePath must be empty or slash-delimited letters, numbers, underscores and hyphens.'
    }
    return ('http://127.0.0.1:{0}{1}' -f $Port,$BasePath)
}

function ConvertTo-HamboneStatus {
    [CmdletBinding()]
    param([Parameter(Mandatory=$true)]$Info)
    if ($null -eq $Info -or $Info -is [array] -or
        -not $Info.PSObject.Properties['ProductName'] -or -not $Info.PSObject.Properties['Version'] -or
        -not $Info.PSObject.Properties['StartupWizardCompleted'] -or
        $Info.ProductName -isnot [string] -or $Info.ProductName -notmatch '^Jellyfin(?: Server)?$' -or
        $Info.Version -isnot [string] -or $Info.Version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(?:\.[0-9]+)?(?:[-+][A-Za-z0-9.-]+)?\z' -or
        $Info.StartupWizardCompleted -isnot [bool]) {
        return [pscustomobject]@{State='UnexpectedResponse';Version='';Detail='Loopback responded, but a Jellyfin identity and wizard state were not confirmed.'}
    }
    $state=if($Info.StartupWizardCompleted){'Ready'}else{'SetupRequired'}
    return [pscustomobject]@{State=$state;Version=$Info.Version;Detail='Jellyfin public health endpoint responded; authentication and media playback are not tested.'}
}

function Get-HamboneStatus {
    [CmdletBinding()]
    param([ValidateRange(1,65535)][int]$Port=8096, [string]$BasePath='')
    $url=Get-HamboneBaseUrl -Port $Port -BasePath $BasePath
    Add-Type -AssemblyName System.Net.Http
    $handler=[System.Net.Http.HttpClientHandler]::new()
    $handler.AllowAutoRedirect=$false
    $handler.UseProxy=$false
    $client=[System.Net.Http.HttpClient]::new($handler)
    $client.Timeout=[TimeSpan]::FromSeconds(3)
    $client.MaxResponseContentBufferSize=65536
    $response=$null; $responded=$false
    try {
        $response=$client.GetAsync($url+'/System/Info/Public').GetAwaiter().GetResult()
        $responded=$true
        if (-not $response.IsSuccessStatusCode) {
            return [pscustomobject]@{State='UnexpectedResponse';Version='';Detail=('Local HTTP response {0}; Jellyfin not confirmed.' -f [int]$response.StatusCode)}
        }
        $raw=$response.Content.ReadAsStringAsync().GetAwaiter().GetResult()
        $info=ConvertFrom-Json -InputObject $raw -ErrorAction Stop
        return ConvertTo-HamboneStatus -Info $info
    } catch {
        $state=if($responded){'UnexpectedResponse'}else{'Unavailable'}
        return [pscustomobject]@{State=$state;Version='';Detail='Cannot confirm Jellyfin at configured loopback port. Check installation, base path, and tray.'}
    } finally {
        if ($null -ne $response) {$response.Dispose()}
        $client.Dispose(); $handler.Dispose()
    }
}

function Find-HamboneTray {
    [CmdletBinding()]
    param([string]$TrayPath='')
    if ($TrayPath) {
        if ($TrayPath -notmatch '^[A-Za-z]:\\' -or $TrayPath.StartsWith('\') -or
            [IO.Path]::GetFileName($TrayPath) -ine 'Jellyfin.Windows.Tray.exe' -or
            -not (Test-Path -LiteralPath $TrayPath -PathType Leaf)) {throw 'Select an installed local Jellyfin.Windows.Tray.exe file.'}
        return (Get-Item -LiteralPath $TrayPath).FullName
    }
    $roots=@()
    foreach($key in @('HKLM:\SOFTWARE\WOW6432Node\Jellyfin\Server','HKLM:\SOFTWARE\Jellyfin\Server')) {
        if(Test-Path -LiteralPath $key) {
            $entry=Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue
            if($null -ne $entry -and $entry.PSObject.Properties['InstallFolder'] -and $entry.InstallFolder){$roots+=($entry.InstallFolder)}
        }
    }
    foreach($name in @('ProgramFiles','ProgramFiles(x86)')){
        $value=[Environment]::GetEnvironmentVariable($name)
        if($value){$roots+=(Join-Path $value 'Jellyfin\Server')}
    }
    foreach($root in $roots | Select-Object -Unique){
        foreach($relative in @('jellyfin-windows-tray\Jellyfin.Windows.Tray.exe','Jellyfin.Windows.Tray.exe')){
            $candidate=Join-Path $root $relative
            if(Test-Path -LiteralPath $candidate -PathType Leaf){return (Get-Item -LiteralPath $candidate).FullName}
        }
    }
    return $null
}

function Start-HamboneTray {
    [CmdletBinding()]
    param([ValidateRange(1,65535)][int]$Port=8096, [string]$BasePath='', [string]$TrayPath='')
    # Refuse to launch another instance while a server/tray/service already exists.
    $status=Get-HamboneStatus -Port $Port -BasePath $BasePath
    if($status.State -in @('Ready','SetupRequired')) {return 'Jellyfin is already responding. Open the web UI.'}
    if($status.State -eq 'UnexpectedResponse'){throw 'The configured port responded unexpectedly. Resolve the port conflict before starting.'}
    if(Get-Process -Name 'Jellyfin.Windows.Tray','jellyfin' -ErrorAction SilentlyContinue){return 'Jellyfin or its tray is already running. Use the official tray Start menu and refresh status.'}
    $service=Get-Service -Name 'JellyfinServer' -ErrorAction SilentlyContinue
    if($null -ne $service -and $service.Status -ne 'Stopped'){return 'Existing Jellyfin Windows service is active or starting. Use its official controls.'}
    $tray=Find-HamboneTray -TrayPath $TrayPath
    if(-not $tray){throw 'Official tray executable not found. Install Jellyfin using its official Windows installer, or supply -TrayPath.'}
    Start-Process -FilePath $tray -WorkingDirectory (Split-Path -Parent $tray)
    return 'Official Jellyfin tray launched. Wait for the server and Refresh; no readiness claim yet.'
}

Export-ModuleMember -Function Get-HamboneBaseUrl,ConvertTo-HamboneStatus,Get-HamboneStatus,Find-HamboneTray,Start-HamboneTray
