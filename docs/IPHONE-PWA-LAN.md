# Install Hambone on iPhone

**HMS.exe is the only program you need to launch.** Its public GitHub Pages
launcher ([Hambone Media Client](https://hambonesoftware.github.io/Hambone-Media-Client/))
is an installable preview/connection page. The full PWA lives on your own
trusted HTTPS server so login sessions and media stay private.

1. Start HMS.exe on the PC, confirm/browse your media folder, and choose a
   password. Safe defaults (admin username, automatic first scan, local mode)
   are prefilled; **More options** are optional. If upgrading, first exit the previous tray
   and back up its local database.
2. Find the Hambone tray icon. Stop the server, choose **Settings**, and
   turn on **Watch on your phone and other devices at home**. Choose your PC's private IPv4 address from the
   suggested local addresses (or enter it) and choose a free port (8443 is a useful example). The PC and iPhone should be on the
   same trusted home Wi-Fi/network. If you need the PC's IP, open Windows
   Settings → Network & internet → connection properties → IPv4 address.
3. Choose **Save and start**. HMS can create a private local CA and server certificate
   for the specified IP. It does not change the firewall, router, or any
   trust store. If asked, allow HTTPS only on your trusted private network.
   Do not enable public access or router forwarding.
4. In the tray's **Mobile access / copy details**, copy the actual URL and
   locate the displayed **hambone-root.cer** public certificate. Transfer
   only that public certificate to your own iPhone (e.g. your own trusted
   file-sharing account). Confirm the name and SHA-256 fingerprint against
   the local file; never transfer server-key.pem, the database or logs.
   Install the downloaded certificate profile, then go to Settings >
   General > About > Certificate Trust Settings to enable full trust for
   this specific certificate. [Apple's certificate trust instructions](https://support.apple.com/en-us/102390)
   describe the manual requirement. This is a trust anchor: only trust one
   you generated on your own PC, and remove its trust when no longer needed.
5. Open the exact HTTPS /client/ address shown by HMS in Safari. Sign in to
   your existing local account, tap Share → Add to Home Screen, and open the
   app from its icon. Do not proceed past certificate warnings.

The certificate is specific to that IP and valid for 180 days; the root
signing key is generated in memory and not saved. If the address changes or
the cert expires, stop the server, reopen Settings and regenerate the cert.
Remove old CA trust on your iPhone and install the new public root. The
private server key stays on the PC.

The full app supports browser-compatible direct media without FFmpeg.
Conversion and the selected-audio/adaptive modes require local trusted
FFmpeg/FFprobe. The public Pages launcher/demo only navigates to your
chosen HTTPS server; it never collects login credentials or accesses your
library. The actual server app caches only public shell assets, not media
or personal data. Phone/PC installation remains actual-device acceptance,
not something the automated desktop tests can claim.
