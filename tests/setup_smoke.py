"""Interactive native first-run setup smoke, no PowerShell or real user media."""
import json, os, pathlib, secrets, subprocess, tempfile, socket, time, urllib.request
import pexpect
ROOT=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))
with tempfile.TemporaryDirectory(prefix="hambone-native-setup-") as td:
    root=pathlib.Path(td);media=root/"Media Library";media.mkdir();data=root/"private"
    movie=media/"fixture.mp4"
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=160x90:rate=10","-t","1","-c:v","libx264","-pix_fmt","yuv420p",str(movie)],check=True)
    occupied=socket.socket();occupied.bind(("127.0.0.1",8096));occupied.listen()
    password=secrets.token_urlsafe(22)
    args=["--data-dir",str(data),"setup"]
    child=pexpect.spawn(str(binary),args,encoding="utf-8",timeout=30)
    for prompt,answer in [("Primary media directory:",str(media)),("Optional trusted ffmpeg.exe",""),("Optional trusted ffprobe.exe",""),("Auto-scan interval","15"),("Local dashboard port",""),("First administrator username",""),("Local password",password),("Confirm password",password)]:
        child.expect_exact(prompt);child.sendline(answer)
    child.expect("Hambone setup saved");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    config=data/"launcher.json";before=config.read_bytes();settings=json.loads(before)
    assert pathlib.Path(settings["media"])==media.resolve()
    assert settings["ffmpeg"] is None and settings["ffprobe"] is None
    assert settings["encoder"]=="cpu" and settings["scanInterval"]==15
    assert password.encode() not in before
    assert 1<=settings["port"]<=65535 and settings["port"]!=8096
    subprocess.run([str(binary),"--data-dir",str(data),"check-admin"],check=True)
    rerun=subprocess.run([str(binary),*args],check=True,capture_output=True,text=True)
    assert "Existing local administrator retained" in rerun.stdout
    assert config.read_bytes()==before
    marker=data/"tray-stop-1234-fixture.signal"
    nonce=secrets.token_hex(16)
    env=dict(os.environ,HAMBONE_TRAY_STOP_FILE=str(marker),HAMBONE_TRAY_INSTANCE=nonce)
    port=settings["port"]
    server=subprocess.Popen([str(binary),"--data-dir",str(data),"serve","--media-root",str(media),"--bind","127.0.0.1","--port",str(port)],env=env)
    try:
        for _ in range(100):
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{port}/api/health",timeout=.25) as response:
                    health=json.load(response)
                    assert health["name"]=="Hambone Media Server" and health["tray_instance"]==nonce
                    break
            except OSError:time.sleep(.1)
        else:raise RuntimeError("alternate-port server not ready")
        base=f"http://127.0.0.1:{port}"
        def http(path,method="GET",payload=None,token=None,range_header=None):
            headers={}
            if payload is not None:headers["Content-Type"]="application/json"
            if token:headers["Authorization"]="Bearer "+token
            if range_header:headers["Range"]=range_header
            request=urllib.request.Request(base+path,method=method,headers=headers,data=json.dumps(payload).encode() if payload is not None else None)
            with urllib.request.urlopen(request,timeout=15) as response:return response.status,response.read()
        status,body=http("/api/auth/login","POST",{"username":"admin","password":password})
        assert status==200
        token=json.loads(body)["token"]
        assert http("/api/admin/scan","POST",token=token)[0]==200
        item=json.loads(http("/api/media",token=token)[1])["items"][0]
        status,body=http(f"/api/media/{item['id']}/stream",token=token,range_header="bytes=8-31")
        assert status==206 and body==movie.read_bytes()[8:32]
        assert json.loads(config.read_bytes())["port"]==port
        with socket.create_connection(("127.0.0.1",8096),timeout=1):pass
        marker.touch()
        assert server.wait(timeout=5)==0
        with socket.create_connection(("127.0.0.1",8096),timeout=1):pass
    finally:
        if server.poll() is None:server.kill();server.wait()
        occupied.close()
    print("PASS: native setup persists alternate port, actual login and byte-range playback, readiness and graceful stop leave unrelated 8096 listener unaffected; rerun preserves config")
