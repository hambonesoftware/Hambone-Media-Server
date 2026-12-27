"""Real server's local tray stop signal; no Windows GUI claims."""
import os,pathlib,secrets,socket,subprocess,tempfile,time,urllib.request
import pexpect
ROOT=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))
with tempfile.TemporaryDirectory(prefix="hambone-tray-stop-") as td:
    root=pathlib.Path(td);data=root/"data";media=root/"media";media.mkdir();password=secrets.token_urlsafe(20)
    child=pexpect.spawn(str(binary),["--data-dir",str(data),"create-user","--username","fixture","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(password);child.expect("Confirm password");child.sendline(password);child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    marker=data/"tray-stop-test.signal"
    env={**os.environ,"HAMBONE_TRAY_STOP_FILE":str(marker)}
    server=subprocess.Popen([str(binary),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port)],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        url=f"http://127.0.0.1:{port}/api/health"
        for _ in range(100):
            try:
                with urllib.request.urlopen(url,timeout=1) as resp:
                    if resp.status==200:break
            except OSError:time.sleep(.15)
        else:raise RuntimeError("server did not start")
        marker.touch(exist_ok=False)
        assert server.wait(timeout=15)==0,"tray stop did not shut down cleanly"
        print("PASS: real server gracefully exits on private tray stop marker")
    finally:
        if server.poll() is None:server.terminate();server.wait(timeout=10)
