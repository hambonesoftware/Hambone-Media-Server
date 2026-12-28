# Install Hambone on iPhone

A PC running Hambone and a trusted private Wi-Fi network are required. The
normal Windows tray defaults to loopback-only, so it cannot be reached
from the phone. Use the optional private HTTPS launcher instead.

1. Finish the normal tray setup, including the first local account and media
   directory. Exit the tray (which stops its server).
2. Extract all files of the PWA-enabled Windows archive into the same folder.
   Double-click `Start-Hambone-LAN.cmd`. If Windows blocks the script, use
   the manual secure LAN steps in [SECURE-LAN.md](SECURE-LAN.md); do not loosen
   execution policy for the whole PC. Select your PC's private IPv4 address
   and a free HTTPS port (8443 is suggested). The launcher uses your existing
   local database and optional FFmpeg settings, and generates local TLS files
   for this address on first run. It does not change network settings.
3. Privately transfer only the displayed **hambone-root.cer** (the public CA
   certificate) to your own iPhone, e.g. through your own trusted file-share
   account. Verify the exact filename and SHA-256 fingerprint against the
   local file. Do not transfer the server private key or database. Install
   the downloaded certificate profile, then in Settings > General > About >
   Certificate Trust Settings enable full trust for this specific certificate.
   See [Apple's trust instructions](https://support.apple.com/en-us/102390).
   This is a new trust anchor; only trust the certificate you generated yourself,
   and remove it when you stop using the server.
4. Connect your iPhone to the same trusted network. In Safari visit the
   exact HTTPS /client/ URL printed by the launcher. Do not bypass a certificate
   warning. Tap Share > Add to Home Screen and open Hambone from its icon.
   Sign in using your existing local Hambone account.
5. If needed, allow only the chosen port on Windows' private trusted network.
   There is no router forwarding, public listener or automatic firewall rule.
   Direct play of a compatible MP4 works without FFmpeg; conversion/audio
   selection requires the trusted local FFmpeg/FFprobe installation.
6. Stop the LAN process with Ctrl+C before switching back to the normal tray.

The leaf certificate is valid for 180 days and exact IP only. The CA signing
key is generated in memory and never saved; the server leaf key stays in the
PC's local app data. If the IP changes or a certificate expires, move the old
certificate directory aside (do not overwrite it), remove the old CA trust
on the phone and generate a fresh set. Never send or publish the leaf private
key. If you already have a trusted private HTTPS certificate, the manual CLI
works with it; you do not need the launcher-generated CA.

The public GitHub Pages entry point is a launcher/demo, not a remote proxy.
The actual installed PWA is served by your own trusted HTTPS Hambone origin,
keeping login cookies and media off GitHub completely. The local service
worker caches only public client shell files and never API/media data.
