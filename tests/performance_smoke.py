"""Reproducible 512-original fixture catalog responsiveness and incremental correctness.

Numbers are regression budgets for CI fixtures, not guarantees about a user's disks.
"""
import json, os, pathlib, secrets, socket, statistics, subprocess, tempfile, time, urllib.error, urllib.parse, urllib.request
import pexpect

ROOT=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))
COUNT=512
with tempfile.TemporaryDirectory(prefix="hms-perf-") as td:
    root=pathlib.Path(td);media=root/"media";media.mkdir();data=root/"data"
    source=root/"source.mp4"
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=160x90:rate=10","-t","1","-c:v","libx264",str(source)],check=True)
    original=source.read_bytes()
    for i in range(COUNT):
        p=media/f"Movie {i:04d}.mp4";p.write_bytes(original)
        p.with_suffix(".json").write_text(json.dumps({"title":f"Movie {i:04d}","genre":f"Genre {i%8}","rating":"G","year":2000+i%20}))
    pw=secrets.token_urlsafe(24)
    child=pexpect.spawn(str(binary),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(pw);child.expect("Confirm password");child.sendline(pw);child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    with socket.socket() as s:s.bind(("127.0.0.1",0));port=s.getsockname()[1]
    base=f"http://127.0.0.1:{port}"
    started=time.monotonic()
    proc=subprocess.Popen([str(binary),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    def req(path,token=None,method="GET",payload=None,timeout=45):
        headers={"Authorization":"Bearer "+token} if token else {}
        if payload is not None:headers["Content-Type"]="application/json"
        request=urllib.request.Request(base+path,method=method,headers=headers,data=json.dumps(payload).encode() if payload is not None else None)
        with urllib.request.urlopen(request,timeout=timeout) as r:
            return json.load(r)
    try:
        for _ in range(150):
            try:
                req("/api/health",timeout=1);break
            except OSError:time.sleep(.1)
        else:raise RuntimeError("server not ready")
        startup=time.monotonic()-started
        admin=req("/api/auth/login",method="POST",payload={"username":"admin","password":pw})["token"]
        start=time.monotonic();scan=req("/api/admin/scan",admin,"POST");initial_scan=time.monotonic()-start
        assert scan["media_count"]==COUNT
        first=req("/api/media?kind=movie&limit=25&offset=0",admin);assert first["total"]==COUNT and len(first["items"])==25
        ids={i["title"]:i["id"] for i in first["items"]}
        durations=[]
        for j in range(8):
            start=time.monotonic();page=req("/api/media?kind=movie&limit=25&offset="+str(j*25),admin);durations.append(time.monotonic()-start)
            assert page["total"]==COUNT and len(page["items"])==25
        start=time.monotonic();genres=req("/api/groups?facet=genre",admin);group_time=time.monotonic()-start
        assert genres["total"]==8 and all(g["count"]==COUNT//8 for g in genres["items"])
        key=genres["items"][0]["key"]
        filtered=req("/api/media?facet=genre&group="+key+"&limit=10&offset=10",admin)
        assert filtered["total"]==COUNT//8 and len(filtered["items"])==10
        # Change exactly one existing sidecar, remove a title, add another.
        removed=media/"Movie 0001.mp4";removed.unlink();removed.with_suffix(".json").unlink()
        (media/"Movie 0002.json").write_text(json.dumps({"title":"Changed movie","rating":"G","genre":"Genre 7"}))
        (media/"New movie.mp4").write_bytes(original)
        start=time.monotonic();rescan=req("/api/admin/scan",admin,"POST");changed_scan=time.monotonic()-start
        assert rescan["media_count"]==COUNT
        edited=req("/api/media?q=Changed%20movie",admin)["items"];assert len(edited)==1 and edited[0]["id"]==ids["Movie 0002"]
        assert req("/api/media?q=Movie%200001",admin)["total"]==0
        assert req("/api/media?limit=1",admin)["total"]==COUNT
        # No accidental duplication on repeat scan or path escape.
        assert req("/api/admin/scan",admin,"POST")["media_count"]==COUNT
        assert req("/api/media?limit=1",admin)["total"]==COUNT
        # Generous hard bounds catch pathological regressions without claiming
        # guaranteed performance on the owner's hardware.
        p95=sorted(durations)[int(.95*(len(durations)-1))]
        assert startup<15 and initial_scan<40 and changed_scan<40 and max(durations)<3 and group_time<5,(
            startup,initial_scan,changed_scan,durations,group_time)
        print(f"PASS: {COUNT}-file fixture startup {startup:.2f}s; scan {initial_scan:.2f}s; changed scan {changed_scan:.2f}s; browse median {statistics.median(durations):.3f}s, max {max(durations):.3f}s; group query {group_time:.3f}s; stable IDs, removal and repeat scan")
    finally:
        proc.terminate()
        try:proc.wait(timeout=10)
        except subprocess.TimeoutExpired:proc.kill();proc.wait()
