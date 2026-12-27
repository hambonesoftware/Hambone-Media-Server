# Hambone Media Server

A self-hosted, local-first media server project for Windows PCs, with a separate iPhone/iPad PWA planned. The media engine is [Jellyfin](https://github.com/jellyfin/jellyfin), an independent free and open-source media system. Hambone adds a Windows manager and, later, an original client.

## Windows setup (first release)

1. On your PC, download this repository using Code → Download ZIP. Extract it into a dedicated folder.
2. Double-click `Start-Hambone.cmd`. The manager runs Windows PowerShell 5.1; do not disable Windows execution policy globally. If Windows blocks downloaded scripts, verify the source first and unblock only the downloaded ZIP before extracting, or run the scripts under your normal approved execution policy.
3. If Jellyfin is not installed, choose **Official installer / updates**. Download its Windows stable installer from the official website, run it interactively, and choose standard/tray install for a personal PC. Do not create inbound public firewall rules or enable router port mapping.
4. In Hambone, choose **Start official Jellyfin tray**, wait a few seconds and **Refresh local status**. When the status is **SetupRequired**, choose **Open Jellyfin / local login**. Create a strong local administrator password, add folders containing media you have rights to use, and disable remote access during the setup wizard. No Jellyfin or Hambone cloud account is needed.
5. Once a library is indexed, play a sample on the PC and create separate local user accounts as needed. Keep media folders outside this repository. Confirm permissions using a normal user account before using family profiles.

If using a non-default port, URL prefix or tray path, launch the PowerShell entry point with `-Port`, `-BasePath`, or `-TrayPath`. The manager only probes loopback and never logs in, installs automatically, alters router/firewall rules, or force-stops the server. Use the official Jellyfin tray/dashboard for graceful shutdown, configuration, and updates.

The Windows manager does not yet embed the full Jellyfin dashboard; it links to the official local browser UI so all upstream features remain accessible.

## Feature plan

See [the comprehensive product plan](docs/PRODUCT-PLAN.md) for the server and separate iOS PWA milestones, feature matrix, security boundary and acceptance tests. The iOS repo and same-origin trusted HTTPS deployment are next; no remote client is implemented yet.

## Test

On Windows, run `powershell.exe -NoProfile -File .\tests\Test-Manager.ps1`. GitHub Actions is configured to execute core checks under Windows PowerShell 5.1 and PowerShell 7. These tests do not install or run Jellyfin or test physical playback. Real PC/IPhone testing is a distinct acceptance gate.

## Upstream and privacy

Official [Windows installation](https://jellyfin.org/docs/general/installation/windows/), [local users](https://jellyfin.org/docs/general/server/users/), and [networking](https://jellyfin.org/docs/general/post-install/networking/) docs. Jellyfin is GPL-2.0, independently maintained; this repo does not bundle its binaries. Do not commit media files, library paths, credentials, API keys, private user databases, logs or certificates.
