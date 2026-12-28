# Install the Hambone mobile web app

The mobile PWA is a separately maintained static project. The **same Rust
server** serves it at `/client/` and retains all existing authentication,
parental controls, library permissions and media routes. It requires no
separate hosted account or proxy. A public GitHub Pages landing page/demo can navigate you to your private server's `/client/` URL; it never performs private API calls or login. Open the actual server origin before entering credentials.

## Put the trusted client package on the PC

A complete Windows release may already contain a `client` directory next
to `hambone-media-server.exe`. If not, download the reviewed public asset
snapshot from the matching client release, and place its eight public
files there (not the repository's tests or source metadata):

```text
hambone-media-server.exe
hambone-media-tray.exe
client/
  index.html
  app.js
  style.css
  manifest.webmanifest
  sw.js
  icon-192.png
  icon-512.png
  apple-touch-icon.png
```

Alternatively use `serve --client-dir "C:\Trusted\HamboneClient\public"`
with an absolute local path. Only install client code from a trusted
release or code you have reviewed: its JavaScript runs in the same origin
as your authenticated server. Keep this directory separate from media
libraries and writable shared folders. The server loads the exact
allowlisted files at startup (2 MiB each / 8 MiB total), rejects symlink
files and invalid packages, and serves no arbitrary directory paths.
Restart after replacing the package. With no package, the existing server
dashboard still works and `/client/` returns 404.

## Local preview

Start the tray as usual. Its default listener is loopback-only; use the
actual local port shown in its Status menu, e.g.
`http://127.0.0.1:8096/client/`, on the PC. This is a PC-only preview,
not an address an iPhone can use.

## Private home-network iPhone access

For a guided private IPv4 setup, the Windows package includes the optional [LAN launcher](IPHONE-PWA-LAN.md). The manual command below remains available for other certificates and hostnames.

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
