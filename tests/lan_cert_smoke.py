"""Real TLS handshake with locally generated certificate, no trust-store writes."""
import json
import os
import pathlib
import socket
import ssl
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

import pexpect

ROOT=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HAMBONE_BIN", ROOT/"target/debug/hambone-media-server"))
with tempfile.TemporaryDirectory(prefix="hambone-local-cert-") as td:
    root=pathlib.Path(td);data=root/"data";media=root/"media";media.mkdir()
    cert=root/"cert"
    subprocess.run([str(binary),"lan-cert","--ip","127.0.0.1","--output",str(cert)],check=True)
    subprocess.run(["openssl","verify","-purpose","sslserver","-verify_ip","127.0.0.1","-CAfile",str(cert/"hambone-root.pem"),str(cert/"server-chain.pem")],check=True)
    original=(cert/"server-key.pem").read_bytes()
    assert subprocess.run([str(binary),"lan-cert","--ip","127.0.0.1","--output",str(cert)],capture_output=True).returncode!=0
    assert (cert/"server-key.pem").read_bytes()==original
    assert len(list(cert.iterdir()))==4
    child=pexpect.spawn(str(binary),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline("synthetic-password-123")
    child.expect("Confirm password");child.sendline("synthetic-password-123")
    child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    base=f"https://127.0.0.1:{port}"
    server=subprocess.Popen([str(binary),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port),"--bind","127.0.0.1","--host","127.0.0.1","--tls-cert",str(cert/"server-chain.pem"),"--tls-key",str(cert/"server-key.pem"),"--client-dir",str(ROOT/"client")],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    context=ssl.create_default_context(cafile=str(cert/"hambone-root.pem"))
    try:
        for _ in range(100):
            try:
                with urllib.request.urlopen(base+"/api/health",context=context,timeout=1) as r:
                    assert json.load(r)["name"]=="Hambone Media Server"
                break
            except OSError:time.sleep(.15)
        else:raise RuntimeError("TLS server did not start")
        with urllib.request.urlopen(base+"/client/",context=context) as r:
            assert r.status==200 and b"Hambone Media" in r.read()
        try:
            urllib.request.urlopen(base+"/client/",context=ssl.create_default_context(),timeout=3)
            raise AssertionError("untrusted root accepted")
        except urllib.error.URLError as e:
            assert isinstance(e.reason,ssl.SSLCertVerificationError),str(e)
        print("PASS: generated private CA/leaf verified, trusted HTTPS serves PWA, untrusted root rejected, no overwrite")
    finally:
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait(timeout=10)
