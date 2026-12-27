"""TLS acceptance via the actual server process, OpenSSL, pexpect, stdlib HTTPS.
The synthetic ephemeral certificate is explicitly trusted by the test only."""
import http.client
import json
import os
from pathlib import Path
import secrets
import socket
import ssl
import subprocess
import tempfile
import time
import pexpect

ROOT = Path(__file__).resolve().parents[1]
binary = Path(os.environ.get("HAMBONE_BIN", ROOT / "target/debug/hambone-media-server"))

with tempfile.TemporaryDirectory(prefix="hambone-tls-") as td:
    root = Path(td)
    media = root / "media"
    media.mkdir()
    data = root / "data"
    secret = secrets.token_urlsafe(20)
    child = pexpect.spawn(str(binary), ["--data-dir", str(data), "create-user",
                                        "--username", "tls_admin", "--admin"],
                           encoding="utf-8", timeout=30)
    child.expect("Local password")
    child.sendline(secret)
    child.expect("Confirm password")
    child.sendline(secret)
    child.expect("Local user created")
    child.expect(pexpect.EOF)
    child.close()
    assert child.exitstatus == 0

    cert, key = root / "cert.pem", root / "key.pem"
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-sha256",
                    "-days", "1", "-nodes", "-subj", "/CN=127.0.0.1",
                    "-addext", "subjectAltName=IP:127.0.0.1",
                    "-out", str(cert), "-keyout", str(key)],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    # Certificate/host verification remains enabled; trust only this generated fixture.
    ctx = ssl.create_default_context(cafile=str(cert))
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    host = f"127.0.0.1:{port}"
    origin = f"https://{host}"
    base = [str(binary), "--data-dir", str(data), "serve",
            "--media-root", str(media), "--port", str(port)]
    denied = subprocess.run(base + ["--bind", "192.168.50.5"], capture_output=True,
                            text=True, timeout=10)
    assert denied.returncode != 0 and "HTTPS" in denied.stderr
    server = subprocess.Popen(base + ["--tls-cert", str(cert), "--tls-key", str(key),
                                      "--host", "127.0.0.1"],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    def request(path, *, method="GET", payload=None, extra=None):
        headers = {"Host": host}
        if extra:
            headers.update(extra)
        body = None
        if payload is not None:
            body = json.dumps(payload).encode()
            headers["Content-Type"] = "application/json"
        conn = http.client.HTTPSConnection("127.0.0.1", port, context=ctx, timeout=10)
        try:
            conn.request(method, path, body=body, headers=headers)
            r = conn.getresponse()
            return r.status, dict(r.getheaders()), r.read()
        finally:
            conn.close()
    try:
        for _ in range(100):
            try:
                if request("/api/health")[0] == 200:
                    break
            except OSError:
                time.sleep(.15)
        else:
            raise RuntimeError("HTTPS server did not start")
        # Plain HTTP must be rejected on the TLS listener, not downgraded.
        plain = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        try:
            plain.request("GET", "/api/health")
            r = plain.getresponse()
            assert r.status >= 400
        except (OSError, http.client.HTTPException):
            pass
        finally:
            plain.close()
        # TLS without explicit trust must fail; never skip certificate checks.
        bad_tls = http.client.HTTPSConnection("127.0.0.1", port, timeout=5)
        try:
            bad_tls.request("GET", "/api/health")
            raise AssertionError("Untrusted certificate unexpectedly accepted")
        except ssl.SSLCertVerificationError:
            pass
        finally:
            bad_tls.close()
        assert request("/api/health", extra={"Host": "other.invalid"})[0] == 403
        assert request("/api/health", extra={"Host": "127.0.0.1"})[0] == 403
        assert request("/api/health", extra={"Origin": "http://" + host})[0] == 403
        assert request("/api/media")[0] == 401
        credentials = {"username": "tls_admin", "password": secret}
        status, headers, _ = request("/api/auth/login", method="POST", payload=credentials,
                                      extra={"Origin": origin})
        assert status == 200
        cookie_headers = {k.lower(): v for k, v in headers.items()}
        set_cookie = cookie_headers["set-cookie"]
        assert "; Secure" in set_cookie and "; HttpOnly" in set_cookie and "SameSite=Strict" in set_cookie
        cookie = set_cookie.split(";")[0]
        assert request("/api/auth/me", extra={"Cookie": cookie})[0] == 200
        assert request("/api/admin/scan", method="POST", extra={"Cookie": cookie})[0] == 403
        assert request("/api/admin/scan", method="POST",
                       extra={"Cookie": cookie, "Origin": "http://" + host})[0] == 403
        assert request("/api/admin/scan", method="POST",
                       extra={"Cookie": cookie, "Origin": origin})[0] == 200
        status, headers, _ = request("/api/auth/logout", method="POST",
                                     extra={"Cookie": cookie, "Origin": origin})
        assert status == 204
        assert "; Secure" in {k.lower(): v for k, v in headers.items()}["set-cookie"]
        assert request("/api/auth/me", extra={"Cookie": cookie})[0] == 401
        # One successful login above + seven bad guesses exhaust the actual IP's quota.
        for attempt in range(7):
            assert request("/api/auth/login", method="POST",
                           payload={"username": "tls_admin", "password": "wrong"},
                           extra={"X-Forwarded-For": f"192.168.2.{attempt + 1}"})[0] == 401
        status, headers, _ = request("/api/auth/login", method="POST", payload=credentials,
                                      extra={"X-Forwarded-For": "198.51.100.1"})
        assert status == 429 and {k.lower(): v for k, v in headers.items()}["retry-after"] == "60"
        print("PASS: actual HTTPS, certificate trust, no plaintext downgrade, exact Host/origin, Secure cookie login/logout, direct-peer rate limiting")
    finally:
        server.terminate()
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait(timeout=10)
