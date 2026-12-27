#requires -Version 5.1
[CmdletBinding()]
param([ValidateSet('Gui','Status','Start','Open','Install','Update','Stop')][string]$Action='Gui',
      [ValidateRange(1,65535)][int]$Port=8096,[string]$BasePath='',[string]$TrayPath='')
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
if($env:OS -ne 'Windows_NT'){throw 'This manager requires Windows; use the upstream Jellyfin installation guide for other systems.'}
Import-Module (Join-Path $PSScriptRoot 'Hambone.Server.psm1') -Force
$base=Get-HamboneBaseUrl -Port $Port -BasePath $BasePath
$downloads='https://jellyfin.org/downloads/'
$setup='https://jellyfin.org/docs/general/post-install/setup-wizard/'
$stopText='Right-click the official Jellyfin tray icon and choose Stop. If there is no tray, open the Jellyfin web administrator dashboard and use the server shutdown/restart controls. This manager never force-kills a process.'
$updateText='Use the official Jellyfin stable Windows installer. Back up the server first; stop Jellyfin from its tray, then run the installer yourself. No automatic installs or update.'
function Open-LocalWeb {
    $status=Show-Status
    if($status.State -notin @('Ready','SetupRequired')){throw 'Jellyfin was not confirmed at the local URL. Start the server and refresh first.'}
    Start-Process ($base+'/web/index.html')
}
function Show-Status {Get-HamboneStatus -Port $Port -BasePath $BasePath}
function Start-Server {Start-HamboneTray -Port $Port -BasePath $BasePath -TrayPath $TrayPath}
switch($Action){
    'Status' {Show-Status;return}
    'Start' {Start-Server;return}
    'Open' {Open-LocalWeb;return}
    'Install' {Start-Process $downloads;return}
    'Update' {Write-Output $updateText;Start-Process $downloads;return}
    'Stop' {Write-Output $stopText;return}
}
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()
$form=New-Object System.Windows.Forms.Form
$form.Text='Hambone Media Server | Windows manager';$form.Width=650;$form.Height=470;$form.StartPosition='CenterScreen'
$form.MinimumSize=New-Object System.Drawing.Size(650,470)
$title=New-Object System.Windows.Forms.Label
$title.Text='HAMBONE MEDIA SERVER';$title.Font=New-Object System.Drawing.Font('Segoe UI',18,[System.Drawing.FontStyle]::Bold)
$title.SetBounds(20,14,590,45);$form.Controls.Add($title)
$desc=New-Object System.Windows.Forms.Label
$desc.Text='Local Jellyfin server engine | no Hambone cloud account';$desc.SetBounds(20,62,580,25);$form.Controls.Add($desc)
$box=New-Object System.Windows.Forms.TextBox
$box.Multiline=$true;$box.ReadOnly=$true;$box.ScrollBars='Vertical';$box.SetBounds(20,95,590,100)
$box.Text="Ready to inspect $base. A healthy server does not prove media playback.";$form.Controls.Add($box)
function Set-ManagerText([string]$Text){$box.Text=$Text}
function Add-ManagerButton([string]$Name,[int]$X,[int]$Y,[scriptblock]$Handler){
    $button=New-Object System.Windows.Forms.Button;$button.Text=$Name;$button.SetBounds($X,$Y,285,45)
    $button.Tag=$Handler
    $button.Add_Click({param($sender,$e) try {$invoke=$sender.Tag; & $invoke} catch {Set-ManagerText $_.Exception.Message}})
    $form.Controls.Add($button)
}
Add-ManagerButton 'Refresh local status' 20 210 { $s=Show-Status;Set-ManagerText (('{0}  {1}' -f $s.State,$s.Version)+"`r`n"+$s.Detail) }
Add-ManagerButton 'Start official Jellyfin tray' 325 210 { Set-ManagerText (Start-Server) }
Add-ManagerButton 'Open Jellyfin / local login' 20 265 {Open-LocalWeb;Set-ManagerText 'Browser opened. Complete the wizard or sign in using your Jellyfin account.'}
Add-ManagerButton 'Official installer / updates' 325 265 {Set-ManagerText $updateText;Start-Process $downloads}
Add-ManagerButton 'Setup and library help' 20 320 {Start-Process $setup;Set-ManagerText 'In the setup wizard, choose a local admin with a strong password and add folders you own.'}
Add-ManagerButton 'Stop / restart guidance' 325 320 {Set-ManagerText $stopText}
$footer=New-Object System.Windows.Forms.Label
$footer.Text='LAN setup is manual. This tool changes no router, firewall, Windows service or install settings.'
$footer.SetBounds(20,380,590,40);$form.Controls.Add($footer)
[void]$form.ShowDialog();$form.Dispose()
