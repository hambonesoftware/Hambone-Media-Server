$ErrorActionPreference='Stop'
$repo=Split-Path -Parent $PSScriptRoot
Import-Module (Join-Path $repo 'Hambone.Server.psm1') -Force
$script:passes=0
function Assert-Equal($Actual,$Expected,[string]$Message){
    if($Actual -cne $Expected){throw "$Message (expected $Expected; got $Actual)"}
    $script:passes++
}
function Assert-Throws([scriptblock]$Code,[string]$Message){
    $threw=$false;try{& $Code|Out-Null}catch{$threw=$true};if(-not $threw){throw $Message};$script:passes++
}
Assert-Equal (Get-HamboneBaseUrl) 'http://127.0.0.1:8096' 'Default only targets loopback'
Assert-Equal (Get-HamboneBaseUrl -Port 9090 -BasePath '/media-server') 'http://127.0.0.1:9090/media-server' 'Custom loopback port and base URL'
foreach($bad in @('http://server','//remote','/../a','/a?secret=x','/a%2fb','/a#fragment')){Assert-Throws {Get-HamboneBaseUrl -BasePath $bad} 'Unsafe base path accepted'}
Assert-Throws {Get-HamboneBaseUrl -Port 0} 'Invalid port accepted'
$sample=[pscustomobject]@{ProductName='Jellyfin Server';Version='10.10.0';StartupWizardCompleted=$true;Id='must-not-return';ServerName='not-logged'}
$s=ConvertTo-HamboneStatus -Info $sample; Assert-Equal $s.State 'Ready' 'Ready status'
Assert-Equal $s.Version '10.10.0' 'Version returned'
Assert-Equal ($s.PSObject.Properties.Name -contains 'Id') $false 'No device/server identifiers copied'
$sample.StartupWizardCompleted=$false;Assert-Equal (ConvertTo-HamboneStatus -Info $sample).State 'SetupRequired' 'Wizard state'
$sample.ProductName='Other';Assert-Equal (ConvertTo-HamboneStatus -Info $sample).State 'UnexpectedResponse' 'Reject non-Jellyfin endpoint'
$sample.ProductName='Jellyfin Server';$sample.StartupWizardCompleted='false';Assert-Equal (ConvertTo-HamboneStatus -Info $sample).State 'UnexpectedResponse' 'Reject loosely typed wizard state'
Assert-Throws {Find-HamboneTray -TrayPath 'doesnotexist.exe'} 'Invalid executable was accepted'
$temp=Join-Path ([IO.Path]::GetTempPath()) ('HamboneTest-'+[Guid]::NewGuid().ToString('N'))
try{
    [void](New-Item -ItemType Directory -Path $temp)
    $fake=Join-Path $temp 'Jellyfin.Windows.Tray.exe'
    [void](New-Item -ItemType File -Path $fake)
    Assert-Equal (Find-HamboneTray -TrayPath $fake) (Get-Item -LiteralPath $fake).FullName 'Explicit existing tray path resolves (no execution)'
}finally{if(Test-Path -LiteralPath $temp){Remove-Item -LiteralPath $temp -Recurse -Force}}
foreach($file in @('Hambone-Media-Server.ps1','Hambone.Server.psm1')){
    $tokens=$null;$errors=$null
    [void][System.Management.Automation.Language.Parser]::ParseFile((Join-Path $repo $file),[ref]$tokens,[ref]$errors)
    Assert-Equal (@($errors).Count) 0 "$file parses"
}
Write-Host "PASS: $script:passes manager checks. No engine installed or started; no playback claim."
