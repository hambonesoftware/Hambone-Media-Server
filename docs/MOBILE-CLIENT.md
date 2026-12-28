# Install the Hambone mobile web app

The mobile PWA is a separately maintained static project. The **same Rust
server** serves it at `/client/` and retains all existing authentication,
parental controls, library permissions and media routes. It requires no
separate hosted account or proxy. A public GitHub Pages landing page/demo can navigate you to your private server's `/client/` URL; it never performs private API calls or login. Open the actual server origin before entering credentials.

## Client included in HMS.exe

The normal Windows release compiles in the reviewed eight public files
from the independent client repository. No extra folder needs to be installed.
See [the exact snapshot](../client/SOURCE.md). The server does not load
arbitrary files from beside the binary. Developers may use an explicit
`serve --client-dir "C:\Trusted\HamboneClient\public"` to test a reviewed
alternative client package. Its JavaScript runs in the same origin as the
authenticated server; never use an untrusted client. That explicit loader
reads the eight allowlisted files at startup with size and symlink validation.

## Local preview

Start HMS.exe as usual. Its default listener is loopback-only; use the
actual local port shown in its Status menu, e.g.
`http://127.0.0.1:8096/client/`, on the PC. This is a PC-only preview,
not an address an iPhone can use.

## Private home-network iPhone access

For normal Windows use, configure private HTTPS in the native HMS Settings window: [iPhone setup](IPHONE-PWA-LAN.md). The manual command below is for developer CLI builds and other certificates/hostnames, not required for the user package.

1. On your PC, stop the tray-owned loopback server before manually starting
   this data directory on a private HTTPS listener. Use a stable private
   LAN IP or its actual local DNS name. See [SECURE-LAN.md](SECURE-LAN.md)
   for certificate details. Never use a wildcard or public bind.
2. Obtain a certificate whose SAN matches the exact hostname or IP you will
   use, issued by a trusted CA (your own local CA is suitable). Keep its
   private key only on the PC, in an operator-controlled directory outside
   your library, and install only the CA's public certificate on the
   iPhone if using a private CA. For an installed private CA, iOS may need
   explicit full trust under Settings > General > About > Certificate Trust
   Settings; verify the certificate identity before enabling trust.
   Do not proceed past a certificate warning. See [Apple certificate trust instructions](https://support.apple.com/en-us/102390).
3. Example PowerShell command (replace media path, IP/name and PEM paths
   with your own actual settings; preserve your existing data directory):

   ```powershell
   .\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneMediaServer" serve --media-root "D:\Media" --bind 192.168.1.50 --port 8443 --tls-cert "D:\PrivateCerts\server-chain.pem" --tls-key "D:\PrivateCerts\server-key.pem" --host 192.168.1.50
   ```

   Its certificate must contain IP SAN 192.168.1.50 in this example.
   Add the absolute `--ffmpeg` / `--ffprobe` paths if already configured
   and you want transcoding. Include additional private library roots
   through the existing database, not new HTTP-supplied paths.
4. Keep your iPhone and PC on the same trusted private network. If your
   OS firewall blocks access, an operator can allow only the selected
   port on the private trusted subnet. Hambone does not create firewall
   or router rules and does not expose public HTTP. No port forwarding.
5. In Safari on the iPhone, visit the actual trusted HTTPS address with
   `/client/`, e.g. `https://192.168.1.50:8443/client/`. Sign in with a local
   media account. Use Safari's Share menu and Add to Home Screen if
   available ([Apple Safari web app guide](https://support.apple.com/guide/iphone/iphea86e5236/ios)). The installed app uses the same trusted HTTPS origin.
   If the server is offline or unreachable, protected media remains
   unavailable; the app shell is not an offline movie library.

The client service worker's allowable scope is `/client/`, not the server
root. Shell assets are served with known MIME types and restrictive
same-origin policy. All existing API responses remain no-store;
API/media/auth data must never be added to service-worker caches.
HTTPS sessions use Secure, HttpOnly, SameSite=Strict cookies; no CORS
allowances, auth changes, query credentials, or public Pages bridge.

Automated acceptance tests verify actual HTTP and locally trusted HTTPS
requests, exact assets and MIME types, worker scope, untrusted path
rejection, login/logout and protected API behavior. Physical Safari
installation/playback and private certificate trust still require a real
iPhone and the user's PC.
