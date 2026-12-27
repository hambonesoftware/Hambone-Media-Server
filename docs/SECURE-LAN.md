# Secure LAN and private network configuration

Default operation remains on `127.0.0.1:8096` over HTTP, reachable only
on the PC itself. Local passwords stay within the SQLite-backed Hambone server;
there is no cloud account. Non-loopback operation **requires HTTPS**, an
explicitly selected private interface address, and exact trusted hostnames
or IP addresses. Wildcard binds, public-address binds, and remote HTTP
are rejected. No router port forwarding or network configuration is performed.

## Optional HTTPS on your private network

1. Determine the PC's specific trusted home-network IP address (e.g. by
   Windows `ipconfig`). Set up a stable hostname/IP and obtain a certificate
   with that hostname or IP in its Subject Alternative Name (SAN).
   A local private CA can issue certificates; install only your own CA's
   public certificate in client trust stores, not the CA's private key.
2. Save your server certificate chain and server private key in an
   administrator-controlled directory **outside indexed media and Git**. Use
   OS file permissions to protect the private key. Hambone reads unencrypted
   PEM files; protect the key at rest and never email or upload it.
3. Run the executable from PowerShell, replacing all sample values:

   ```powershell
   .\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneMediaServer" serve --media-root "D:\Media" --bind 192.168.1.50 --port 8443 --tls-cert "D:\PrivateCerts\server-chain.pem" --tls-key "D:\PrivateCerts\server-key.pem" --host media.home.arpa
   ```

   `--host` is repeatable (maximum 16), without a port. The allowlist is
   exact and case-insensitive for hostnames; wildcard names are not accepted.
   If clients will use an IP address, include that IP as a certificate SAN and
   pass another `--host 192.168.1.50`. The certificate must cover every name
   clients actually use. For IPv6 ULA, pass the IPv6 address to `--bind`
   and a DNS name or bracketed IPv6 literal to `--host`.
4. If Windows asks for firewall permissions, authorize only the private
   trusted network and restrict the inbound connection to the chosen port
   and trusted subnet. Never enable a router forwarding rule or public Wi-Fi
   access just to reach the server. This project configures neither.
5. Visit `https://media.home.arpa:8443/` from a client that resolves the name
   to the PC and trusts the certificate issuer. Do not proceed past a
   certificate warning. The browser and API use the same HTTPS origin.
   To revert to local-only access, stop this process and restart the standard
   loopback command without TLS flags.

For personal remote connectivity, a private VPN/overlay address in RFC1918,
RFC6598, or IPv6 ULA space can be supplied with the same HTTPS requirements.
This is not a public-web, automatic port-forwarding, remote gateway, or VPN
provisioner. Production deployments still need review of network access,
availability, certificate renewal and operating-system security. Reverse proxy
headers are intentionally ignored; no proxy trust model has been implemented.

## Verified safeguards

- TLS server uses rustls via axum-server and the ring crypto provider:
  [axum-server documentation](https://docs.rs/crate/axum-server/0.9.2).
- Certificate and key must both parse before the HTTPS listener starts; there
  is no fallback plaintext listener. Clients must verify host and issuer.
- Explicit host plus listener-port validation; HTTP/2 authority is also checked.
  Reject alternate hosts/ports and malformed or duplicated Host/Origin
  headers, even on read requests. Origin is checked against the actual scheme.
- Cookie authentication sets HttpOnly and SameSite=Strict in both modes,
  adds Secure for HTTPS including logout, and requires a same-origin Origin
  header for cookie-authenticated mutation requests.
- No CORS allowance; restrictive CSP, no-store, noreferrer and nosniff.
- Login request attempts are capped at 8 per socket IP and 64 globally
  per 60-second fixed window; invalid requests do not get unlimited Argon2
  work. Forwarded/X-Forwarded-For headers do not change the identity.
  A full window returns HTTP 429 and Retry-After: 60; all counters are volatile
  and reset upon restart. Limits are not a comprehensive DDoS defense.
- Explicit private interface binding alone does **not** authenticate LAN
  clients or prove firewall security; accounts are still mandatory and
  the private firewall remains the operator's responsibility.

## Acceptance

`cargo test --locked --all-targets` includes transport-policy and login
limiter unit tests. `python tests/tls_smoke.py` launches a real executable
and checks verified TLS, plaintext rejection, unsafe bind rejection,
host/origin restrictions, login/logout cookies, authentication and
rate-limit spoof resistance. It needs OpenSSL and pexpect (Linux).
Windows build and actual private network/browser verification remain separate
acceptance tests; no claims of deployment on a user's PC are made.
