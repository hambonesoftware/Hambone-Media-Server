"""Actual native server over HTTP and trusted fixture HTTPS, static mobile package + local auth."""
import http.client, json, os, pathlib, secrets, shutil, socket, ssl, subprocess, tempfile, time
import pexpect

ROOT=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))
assets={
    "index.html":("text/html; charset=utf-8",b"<!doctype html><title>Fixture</title>"),
    "app.js":("text/javascript; charset=utf-8",b"'use strict';"),
    "style.css":("text/css; charset=utf-8",b"body{}"),
    "manifest.webmanifest":("application/manifest+json",b'{"scope":"/client/"}'),
    "sw.js":("text/javascript; charset=utf-8",b"'use strict';"),
    "icon-192.png":("image/png",b"\x89PNG\r\n\x1a\nfixture"),
    "icon-512.png":("image/png",b"\x89PNG\r\n\x1a\nfixture"),
    "apple-touch-icon.png":("image/png",b"\x89PNG\r\n\x1a\nfixture"),
}
with tempfile.TemporaryDirectory(prefix="hambone-client-smoke-") as td:
    root=pathlib.Path(td);media=root/"media";media.mkdir();data=root/"data"
    package=root/"bundle";package.mkdir();client=package/"client";client.mkdir()
    executable=package/binary.name;shutil.copy2(binary,executable)
    # Prefer the exact release snapshot when present; otherwise test the loader
    # contract with synthetic assets. No remote content is fetched.
    for name,(_,body) in assets.items():
        release=ROOT/"client"/name
        (client/name).write_bytes(release.read_bytes() if release.is_file() else body)
    (client/"private.txt").write_text("Not publicly accessible")
    # Place a deliberately incomplete adjacent package beside the executable.
    # Built-in client must ignore it; explicit override is kept under a different path.
    override=root/"explicit-client";shutil.copytree(client,override)
    (client/"index.html").write_text("Unreviewed adjacent asset")
    password=secrets.token_urlsafe(20)
    child=pexpect.spawn(str(executable),["--data-dir",str(data),"create-user","--username","client_admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(password);child.expect("Confirm password");child.sendline(password)
    child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    cert,key=root/"cert.pem",root/"key.pem"
    subprocess.run(["openssl","req","-x509","-newkey","rsa:2048","-sha256","-days","1","-nodes","-subj","/CN=127.0.0.1","-addext","subjectAltName=IP:127.0.0.1","-out",str(cert),"-keyout",str(key)],check=True,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    context=ssl.create_default_context(cafile=str(cert))
    for tls in (False,True):
        with socket.socket() as s:s.bind(("127.0.0.1",0));port=s.getsockname()[1]
        origin=f"{'https' if tls else 'http'}://127.0.0.1:{port}"
        cmd=[str(executable),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port)]
        if tls:cmd+=["--tls-cert",str(cert),"--tls-key",str(key),"--host","127.0.0.1","--client-dir",str(override)]
        server=subprocess.Popen(cmd,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        def request(path,method="GET",body=None,extra=None):
            connection=http.client.HTTPSConnection("127.0.0.1",port,context=context,timeout=10) if tls else http.client.HTTPConnection("127.0.0.1",port,timeout=10)
            headers={}
            if extra:headers.update(extra)
            if body is not None:body=json.dumps(body);headers["Content-Type"]="application/json"
            try:
                connection.request(method,path,body,headers)
                response=connection.getresponse()
                return response.status,{k.lower():v for k,v in response.getheaders()},response.read()
            finally:connection.close()
        try:
            for _ in range(100):
                try:
                    if request("/api/health")[0]==200:break
                except OSError:time.sleep(.15)
            else:raise RuntimeError("server did not start")
            assert request("/client")[0]==307 and request("/client")[1]["location"]=="/client/"
            status,h,body=request("/client/")
            assert status==200 and body==(override/"index.html").read_bytes()
            assert h["content-type"]=="text/html; charset=utf-8"
            assert "manifest-src 'self'" in h["content-security-policy"]
            assert "worker-src 'self'" in h["content-security-policy"]
            for name,(mime,_) in assets.items():
                status,h,body=request("/client/"+name)
                assert status==200 and h["content-type"]==mime,(name,h)
                assert body==(override/name).read_bytes()
                assert h["cache-control"]=="no-store" and h["x-content-type-options"]=="nosniff"
                if name=="sw.js":assert h["service-worker-allowed"]=="/client/"
                else:assert "service-worker-allowed" not in h
            assert request("/client/private.txt")[0]==404
            assert request("/client/%2e%2e%2fprivate.txt")[0] in (400,404)
            assert request("/client/","GET",extra={"Host":"evil.invalid"})[0]==403
            assert request("/api/media")[0]==401
            credentials={"username":"client_admin","password":password}
            assert request("/api/auth/login","POST",credentials,{"Origin":"https://evil.invalid"})[0]==403
            status,h,_=request("/api/auth/login","POST",credentials,{"Origin":origin})
            assert status==200 and "access-control-allow-origin" not in h
            cookie=h["set-cookie"]
            assert "HttpOnly" in cookie and "SameSite=Strict" in cookie and ("; Secure" in cookie)==tls
            session=cookie.split(";")[0]
            status,h,_=request("/api/media",extra={"Cookie":session})
            assert status==200 and h["cache-control"]=="no-store"
            assert request("/api/auth/logout","POST",extra={"Cookie":session,"Origin":origin})[0]==204
            assert request("/api/media",extra={"Cookie":session})[0]==401
        finally:
            server.terminate()
            try:server.wait(timeout=10)
            except subprocess.TimeoutExpired:server.kill();server.wait(timeout=10)
    print("PASS: embedded and explicit mobile shell; ignored adjacent unreviewed asset, exact allowlist/MIME/scope/no-store, trusted HTTPS and same-origin cookie auth; API remains protected")
