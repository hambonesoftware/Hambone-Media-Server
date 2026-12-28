"""Actual Rust server/file download: generated original media and isolated SQLite only."""
import http.cookiejar
import json
import os
import pathlib
import secrets
import shutil
import socket
import ssl
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

import pexpect

ROOT = pathlib.Path(__file__).resolve().parents[1]
BIN = pathlib.Path(os.environ.get("HAMBONE_BIN", ROOT / "target/debug/hambone-media-server"))
FFMPEG = shutil.which("ffmpeg")
assert FFMPEG, "FFmpeg required"

with tempfile.TemporaryDirectory(prefix="hambone-download-") as temp:
    root = pathlib.Path(temp)
    data = root / "data"
    media = root / "media"
    media.mkdir()
    original = media / "Download Fixture.mp4"
    subprocess.run([FFMPEG, "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=24",
                    "-t", "2", "-c:v", "libx264", "-pix_fmt", "yuv420p", str(original)], check=True)
    original_bytes = original.read_bytes()
    (media / "Download Fixture.json").write_text(json.dumps({"rating": "G"}))
    # Sparse synthetic files: exercise file-size and slow-transfer limits without huge disk allocation.
    for name, size in [("Large.mp4", 128*1024**2), ("Oversize.mp4", 8*1024**3+1)]:
        with (media / name).open("wb") as file:
            file.truncate(size)
    admin_pw, user_pw = secrets.token_urlsafe(20), secrets.token_urlsafe(20)
    child = pexpect.spawn(str(BIN), ["--data-dir", str(data), "create-user", "--username", "admin_download", "--admin"],
                          encoding="utf-8", timeout=30)
    child.expect("Local password"); child.sendline(admin_pw)
    child.expect("Confirm password"); child.sendline(admin_pw)
    child.expect("Local user created"); child.expect(pexpect.EOF); child.close()
    assert child.exitstatus == 0
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    url = f"http://127.0.0.1:{port}"
    def session(context=None):
        jar = http.cookiejar.CookieJar()
        handlers=[urllib.request.HTTPCookieProcessor(jar)]
        if context is not None: handlers.append(urllib.request.HTTPSHandler(context=context))
        return urllib.request.build_opener(*handlers), jar
    admin, admin_jar = session()
    user, user_jar = session()
    anonymous, _ = session()
    def req(client, path, method="GET", body=None, expected=200, headers=None):
        hdr = {"Origin": url}
        if headers:
            hdr.update(headers)
        payload = None
        if body is not None:
            payload = json.dumps(body).encode()
            hdr["Content-Type"] = "application/json"
        try:
            with client.open(urllib.request.Request(url+path, data=payload, headers=hdr, method=method), timeout=15) as response:
                status, content, meta = response.status, response.read(), response.headers
        except urllib.error.HTTPError as error:
            status, content, meta = error.code, error.read(), error.headers
        assert status == expected, (method, path, expected, status, content[:300])
        return content, meta
    def j(*args, **kwargs):
        return json.loads(req(*args, **kwargs)[0])
    def start(extra=()):
        server = subprocess.Popen([str(BIN), "--data-dir", str(data), "serve", "--media-root", str(media), "--port", str(port), *extra],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(150):
            try:
                req(admin, "/api/health")
                return server
            except OSError:
                time.sleep(.1)
        server.terminate()
        raise RuntimeError("server never became ready")
    def stop(server):
        server.terminate()
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill(); server.wait()
    def login(client, username, password):
        req(client, "/api/auth/login", "POST", {"username": username, "password": password})
    def slow_get(path):
        s = socket.socket()
        s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 8192)
        s.settimeout(10)
        s.connect(("127.0.0.1",port))
        cookie = "; ".join(f"{c.name}={c.value}" for c in user_jar)
        request = (f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: {cookie}\r\n"
                   f"Origin: {url}\r\nConnection: close\r\n\r\n")
        s.sendall(request.encode())
        head=b""
        while b"\r\n\r\n" not in head:
            head += s.recv(4096)
        assert head.startswith(b"HTTP/1.1 200"),head[:200]
        return s
    server = start()
    cap = "/api/downloads/capabilities"
    policy = "/api/admin/downloads/policy"
    try:
        login(admin,"admin_download",admin_pw)
        assert j(admin,cap)["enabled"] is False
        assert j(admin,policy)=={"enabled":False}
        assert j(admin,"/api/admin/scan","POST")["media_count"]==3
        items={x["title"]:x["id"] for x in j(admin,"/api/media")["items"]}
        download = f"/api/media/{items['Download Fixture']}/download"
        large = f"/api/media/{items['Large']}/download"
        oversized = f"/api/media/{items['Oversize']}/download"
        req(admin,download,expected=403)
        req(anonymous,download,expected=401)
        req(admin,"/api/admin/users","POST",{"username":"user_download","password":user_pw,"admin":False},201)
        account=next(x for x in j(admin,"/api/admin/users") if x["username"]=="user_download")
        access=f"/api/admin/users/{account['id']}/access"
        login(user,"user_download",user_pw)
        req(user,policy,expected=403)
        req(user,policy,"PUT",{"enabled":True},403)
        req(admin,policy,"PUT",{"enabled":True},403,headers={"Origin":"https://untrusted.invalid"})
        assert j(admin,policy,"PUT",{"enabled":True})=={"enabled":True}
        assert j(user,cap)["eligible"] is True
        req(user,download,expected=403,headers={"Sec-Fetch-Site":"same-site"})
        req(user,download,expected=403,headers={"Sec-Fetch-Site":"cross-site"})
        req(user,oversized,expected=413)
        req(user,"/api/media/999999/download",expected=404)
        body,h=req(user,download,"HEAD")
        assert not body and h["Content-Type"]=="video/mp4" and int(h["Content-Length"])==len(original_bytes)
        assert h["Cache-Control"]=="no-store" and h["X-Content-Type-Options"]=="nosniff"
        assert h["Content-Disposition"].startswith('attachment; filename="Hambone-') and "Download Fixture.mp4" in h["Content-Disposition"]
        assert str(root) not in h["Content-Disposition"]
        body,h=req(user,download,headers={"Sec-Fetch-Site":"same-origin"})
        assert body==original_bytes
        saved=root/"saved.mp4"; saved.write_bytes(body)
        subprocess.run([FFMPEG,"-v","error","-i",str(saved),"-f","null","-"],check=True)
        body,h=req(user,download,expected=206,headers={"Range":"bytes=11-29"})
        assert body==original_bytes[11:30] and h["Content-Range"]==f"bytes 11-29/{len(original_bytes)}"
        req(user,download,expected=416,headers={"Range":"bytes=0-10,20-30"})
        req(admin,access,"PUT",{"restricted":True,"libraries":[1],"max_rating":0},204)
        assert j(user,cap)["restricted"] and not j(user,cap)["eligible"]
        req(user,download,expected=403)
        req(user,download,"HEAD",expected=403)
        # Restricted user may stream the permitted G file; explicit downloads are fail-closed.
        assert req(user,download.replace("/download","/stream"))[0]==original_bytes
        req(admin,access,"PUT",{"restricted":False,"libraries":[]},204)
        print("PASS: default off, admin opt-in, same-origin, restricted account and missing/oversize denial, MIME/disposition/HEAD/range and actual decoded byte-identical original")
        slow = slow_get(large)
        try:
            assert j(admin,"/api/admin/diagnostics")["downloads_active"]>=1
            req(user,"/api/admin/diagnostics",expected=403)
            req(user,download,expected=429)
            # Disable during transfer; next requests deny and producer stops after permission poll.
            j(admin,policy,"PUT",{"enabled":False})
            req(user,download,expected=403)
            time.sleep(2.5)
            slow.settimeout(15)
            total=0
            while True:
                chunk=slow.recv(65536)
                if not chunk: break
                total+=len(chunk)
                assert total<128*1024**2, "active transfer continued despite disabling policy"
            assert total<128*1024**2
        finally:
            slow.close()
        assert j(admin,policy,"PUT",{"enabled":True})=={"enabled":True}
        time.sleep(.2)
        assert req(user,download)[0]==original_bytes
        # Rate limit counts actual GET starts, not HEAD or rejected invalid requests.
        got_limit=False
        for _ in range(12):
            try:
                req(user,download)
            except AssertionError as e:
                assert "429" in str(e),e
                got_limit=True
                break
        assert got_limit
        print("PASS: slow transfer interruption, one-account active limit, slot recovery, bounded start rate")
        stop(server)
        server=start()
        login(admin,"admin_download",admin_pw)
        assert j(admin,policy)=={"enabled":True}, "opt-in not persisted"
        assert j(admin,policy,"PUT",{"enabled":False})=={"enabled":False}
        stop(server)
        server=start()
        login(admin,"admin_download",admin_pw)
        assert j(admin,policy)=={"enabled":False}
        print("PASS: admin policy persists across actual restart; disabled state remains fail closed")

        # Same-origin HTTPS download, with explicit trust only in this temporary fixture.
        cert,key=root/"cert.pem",root/"key.pem"
        subprocess.run(["openssl","req","-x509","-newkey","rsa:2048","-sha256","-days","1","-nodes",
                        "-subj","/CN=127.0.0.1","-addext","subjectAltName=IP:127.0.0.1",
                        "-out",str(cert),"-keyout",str(key)],check=True,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        stop(server)
        url=f"https://127.0.0.1:{port}"
        context=ssl.create_default_context(cafile=str(cert))
        admin,admin_jar=session(context)
        user,user_jar=session(context)
        server=start(["--tls-cert",str(cert),"--tls-key",str(key),"--host","127.0.0.1"])
        try:
            urllib.request.urlopen(url+"/api/health",timeout=5)
            raise AssertionError("untrusted certificate accepted")
        except urllib.error.URLError as e:
            assert isinstance(e.reason,ssl.SSLCertVerificationError)
        login(admin,"admin_download",admin_pw)
        assert all(c.secure for c in admin_jar) and len(list(admin_jar))>=1
        req(admin,download,expected=403)
        assert j(admin,policy,"PUT",{"enabled":True})=={"enabled":True}
        login(user,"user_download",user_pw)
        body,h=req(user,download,headers={"Sec-Fetch-Site":"same-origin"})
        assert body==original_bytes and h["Cache-Control"]=="no-store"
        assert h["Content-Disposition"].startswith("attachment;") and h["Content-Type"]=="video/mp4"
        assert j(admin,policy,"PUT",{"enabled":False})=={"enabled":False}
        print("PASS: actual trusted TLS, Secure cookie and same-origin download attachment; untrusted TLS rejected")
    finally:
        stop(server)
