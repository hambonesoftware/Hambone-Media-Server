"""Tests the same HMS executable's hidden engine dispatch on Linux; not a Windows GUI test."""
import os,pathlib,secrets,socket,subprocess,tempfile,time,urllib.request,json
import pexpect
ROOT=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HMS_BIN",ROOT/"target/debug/HMS"))
with tempfile.TemporaryDirectory(prefix="hambone-single-exe-") as td:
    root=pathlib.Path(td);data=root/"data";media=root/"media";media.mkdir();password=secrets.token_urlsafe(20)
    child=pexpect.spawn(str(binary),["--engine","--data-dir",str(data),"create-user","--username","fixture","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(password);child.expect("Confirm password");child.sendline(password);child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    marker=data/"tray-stop-test.signal";nonce=secrets.token_hex(16)
    env={**os.environ,"HAMBONE_TRAY_STOP_FILE":str(marker),"HAMBONE_TRAY_INSTANCE":nonce}
    server=subprocess.Popen([str(binary),"--engine","--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port)],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        url=f"http://127.0.0.1:{port}/api/health"
        for _ in range(100):
            try:
                with urllib.request.urlopen(url,timeout=1) as resp:
                    assert resp.status==200
                    assert json.load(resp)["tray_instance"]==nonce
                break
            except OSError:time.sleep(.15)
        else:raise RuntimeError("HMS engine mode did not start")
        marker.touch(exist_ok=False)
        assert server.wait(timeout=15)==0,"HMS engine mode did not stop gracefully"
        print("PASS: same HMS binary hidden engine mode, local admin, nonce and graceful stop")
    finally:
        if server.poll() is None:server.terminate();server.wait(timeout=10)
