"""Prior 0.7 executable to candidate: actual catalog/config/accounts backup and migration."""
import contextlib
import hashlib
import json
import os
from pathlib import Path
import secrets
import socket
import sqlite3
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
import pexpect

ROOT=Path(__file__).resolve().parents[1]
previous=Path(os.environ["HAMBONE_PREVIOUS_BIN"]).resolve(strict=True)
candidate=Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server")).resolve(strict=True)
assert previous != candidate, "must run separately compiled previous release"
previous_source=Path(os.environ["HAMBONE_PREVIOUS_SOURCE"]).resolve(strict=True)
assert subprocess.check_output(["git","-C",str(previous_source),"rev-parse","HEAD"],text=True).strip()=="9195c15ef482588f1288466961d12cc04f2d4ffb", "unexpected previous release source"
password=secrets.token_urlsafe(24); viewer_password=secrets.token_urlsafe(24)

def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1",0))
        return s.getsockname()[1]

def request(base,path,method="GET",token=None,payload=None):
    headers={}
    if token: headers["Authorization"]="Bearer "+token
    if payload is not None: headers["Content-Type"]="application/json"
    req=urllib.request.Request(base+path,headers=headers,method=method,
        data=json.dumps(payload).encode() if payload is not None else None)
    try:
        with urllib.request.urlopen(req,timeout=10) as response:
            return response.status,response.read()
    except urllib.error.HTTPError as e:
        return e.code,e.read()

def checked(base,path,token=None,method="GET",payload=None,status=200):
    code,raw=request(base,path,method,token,payload)
    assert code==status,(path,code,status)
    return json.loads(raw) if raw and raw[:1] in (b"{",b"[") else raw

def login(base,name,pwd):
    return checked(base,"/api/auth/login",method="POST",payload={"username":name,"password":pwd})["token"]

@contextlib.contextmanager
def serve(binary,data,media,port):
    marker=data/("tray-stop-upgrade-"+secrets.token_hex(8)+".signal")
    env={**os.environ,"HAMBONE_TRAY_STOP_FILE":str(marker),"HAMBONE_TRAY_INSTANCE":secrets.token_hex(16)}
    process=subprocess.Popen([str(binary),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port)],
        env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    base=f"http://127.0.0.1:{port}"
    try:
        for _ in range(100):
            if process.poll() is not None: raise RuntimeError("server exited before readiness")
            try:
                if request(base,"/api/health")[0]==200: break
            except OSError: time.sleep(.1)
        else: raise RuntimeError("server not ready")
        yield base
    finally:
        if process.poll() is None:
            marker.touch()
            try: assert process.wait(timeout=10)==0
            except subprocess.TimeoutExpired: process.kill();process.wait();raise
        if marker.exists(): marker.unlink()

with tempfile.TemporaryDirectory(prefix="hms-upgrade-") as td:
    root=Path(td);media=root/"Generated Media";media.mkdir();data=root/"prior-data";port=free_port()
    for name in ("Family (2021)","Adult (2022)"):
        subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=160x90:rate=10","-t","1",
                        "-c:v","libx264","-pix_fmt","yuv420p",str(media/(name+".mp4"))],check=True)
    (media/"Family (2021).json").write_text(json.dumps({"title":"Family fixture","year":2021,"rating":"G"}))
    (media/"Adult (2022).json").write_text(json.dumps({"title":"Adult fixture","year":2022,"rating":"R"}))
    file_hashes={p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in media.iterdir()}
    child=pexpect.spawn(str(previous),["--data-dir",str(data),"setup"],encoding="utf-8",timeout=30)
    for prompt,answer in [
        ("Primary media directory:",str(media)),("Optional trusted ffmpeg.exe",""),
        ("Optional trusted ffprobe.exe",""),("Auto-scan interval","0"),
        ("Local dashboard port",str(port)),("First administrator username",""),
        ("Local password",password),("Confirm password",password),
    ]:
        child.expect_exact(prompt);child.sendline(answer)
    child.expect("Hambone setup saved");child.expect(pexpect.EOF);child.close()
    assert child.exitstatus==0
    before=(data/"launcher.json").read_bytes()
    assert password.encode() not in before
    # Populate the actual released database via its public HTTP API.
    with serve(previous,data,media,port) as base:
        admin=login(base,"admin",password)
        checked(base,"/api/admin/scan",admin,"POST")
        items=checked(base,"/api/media",admin)["items"]
        ids={i["title"]:i["id"] for i in items}
        family=ids["Family fixture"];adult=ids["Adult fixture"]
        checked(base,f"/api/media/{family}/metadata",admin,"PUT",
            {"title":"Edited Family","year":2021,"rating":"G","summary":"Preserve manual metadata"},204)
        checked(base,"/api/admin/users",admin,"POST",{"username":"viewer","password":viewer_password,"admin":False},201)
        uid=next(u["id"] for u in checked(base,"/api/admin/users",admin) if u["username"]=="viewer")
        checked(base,f"/api/admin/users/{uid}/access",admin,"PUT",{"restricted":True,"libraries":[1],"max_rating":0},204)
        viewer=login(base,"viewer",viewer_password)
        checked(base,f"/api/media/{family}/favorite",viewer,"PUT",{"favorite":True},204)
        checked(base,f"/api/media/{family}/progress",viewer,"PUT",{"position_ms":500,"duration_ms":1000,"completed":False})
        checked(base,"/api/collections",viewer,"POST",{"name":"My list","media_ids":[family]},204)
        assert request(base,f"/api/media/{adult}/stream",token=viewer)[0]==404
    backup=root/"backup.sqlite3"
    subprocess.run([str(previous),"--data-dir",str(data),"backup","--output",str(backup)],check=True,stdout=subprocess.DEVNULL)
    with sqlite3.connect(backup) as db:
        assert db.execute("PRAGMA integrity_check").fetchone()==("ok",)

    # Re-enter setup with an existing configuration; never reset credentials.
    rerun=subprocess.run([str(candidate),"--data-dir",str(data),"setup"],check=True,capture_output=True,text=True,timeout=30)
    assert "Existing local administrator retained" in rerun.stdout
    assert (data/"launcher.json").read_bytes()==before
    def check_preserved(base):
        admin=login(base,"admin",password);viewer=login(base,"viewer",viewer_password)
        checked(base,"/api/admin/scan",admin,"POST")
        items=checked(base,"/api/media",admin)["items"]
        assert {i["title"]:i["id"] for i in items}=={"Edited Family":family,"Adult fixture":adult}
        record=checked(base,f"/api/media/{family}",viewer)
        assert record["metadata"]["summary"]=="Preserve manual metadata" and record["favorite"]
        assert checked(base,f"/api/media/{family}/progress",viewer)["position_ms"]==500
        assert checked(base,"/api/collections",viewer)[0]["media_ids"]==[family]
        assert checked(base,"/api/media?view=favorites",viewer)["total"]==1
        assert checked(base,"/api/media",viewer)["total"]==1
        assert request(base,f"/api/media/{adult}/stream",token=viewer)[0]==404
        assert request(base,f"/api/media/{family}/stream",token=viewer)[0]==200

    with serve(candidate,data,media,port) as base:
        check_preserved(base)
    # Restore the genuine previous-version snapshot to a new data directory,
    # verify revocation before logging in, and check all state remains usable.
    restored=root/"restored"
    subprocess.run([str(candidate),"--data-dir",str(restored),"restore","--source",str(backup)],check=True,stdout=subprocess.DEVNULL)
    with serve(candidate,restored,media,free_port()) as base:
        assert request(base,"/api/auth/me",token=viewer)[0]==401
        check_preserved(base)
    assert {p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in media.iterdir()}==file_hashes
    print("PASS: actual 0.7 database/config upgrade and restored snapshot preserve accounts, stable IDs, metadata, family ACLs, favorites, progress and collections; media unchanged and restored sessions revoked")
