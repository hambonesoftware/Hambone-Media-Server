"""Actual binary + socket, synthetic video only. Requires FFmpeg, FFprobe, pexpect."""
import http.cookiejar
import json
import os
import pathlib
import secrets
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
import pexpect

ROOT=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))

with tempfile.TemporaryDirectory(prefix="hambone-http-") as td:
    root=pathlib.Path(td);media=root/"media";media.mkdir();data=root/"data"
    source=media/"Fixture.webm"
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=320x180:rate=24",
                    "-t","3","-c:v","libvpx","-pix_fmt","yuv420p",str(source)],check=True)
    secret=secrets.token_urlsafe(20)
    child=pexpect.spawn(str(binary),["--data-dir",str(data),"create-user","--username","smoke_admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(secret);child.expect("Confirm password");child.sendline(secret)
    child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    url=f"http://127.0.0.1:{port}"
    server=subprocess.Popen([str(binary),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port),"--ffmpeg",shutil.which("ffmpeg"),"--ffprobe",shutil.which("ffprobe")],
                            stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    jar=http.cookiejar.CookieJar();client=urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar))
    def request(path,method="GET",payload=None,extra=None):
        headers={"Origin":url}
        if extra: headers.update(extra)
        body=None
        if payload is not None:
            body=json.dumps(payload).encode();headers["Content-Type"]="application/json"
        try:
            with client.open(urllib.request.Request(url+path,data=body,headers=headers,method=method),timeout=10) as resp:
                return resp.status,dict(resp.headers),resp.read()
        except urllib.error.HTTPError as error:
            return error.code,dict(error.headers),error.read()
    try:
        for _ in range(100):
            try:
                if request("/api/health")[0]==200:break
            except OSError:time.sleep(.15)
        else:raise RuntimeError("server did not start")
        assert request("/")[0]==200
        assert b"HAMBONE" in request("/")[2]
        assert request("/api/media")[0]==401
        assert request("/api/auth/login","POST",{"username":"smoke_admin","password":"incorrect"})[0]==401
        status,headers,_=request("/api/auth/login","POST",{"username":"smoke_admin","password":secret})
        assert status==200
        assert any("httponly" in v.lower() for k,v in headers.items() if k.lower()=="set-cookie")
        assert request("/api/admin/scan","POST",extra={"Origin":"http://evil.invalid"})[0]==403
        assert json.loads(request("/api/admin/scan","POST")[2])["media_count"]==1
        item=json.loads(request("/api/media")[2])["items"][0];path=f"/api/media/{item['id']}/stream"
        status,headers,partial=request(path,extra={"Range":"bytes=5-29"});assert status==206;assert partial==source.read_bytes()[5:30]
        status,_,full=request(path);assert status==200;assert full==source.read_bytes()
        received=root/"received.webm";received.write_bytes(full)
        probe=subprocess.run(["ffprobe","-v","error","-select_streams","v:0","-show_entries","stream=codec_name","-of","csv=p=0",str(received)],check=True,capture_output=True,text=True)
        assert probe.stdout.strip()=="vp8"
        capabilities=json.loads(request("/api/transcode/capabilities")[2]);assert capabilities["configured"]
        tech=json.loads(request(f"/api/media/{item['id']}/probe")[2]);assert tech["streams"][0]["codec_name"]=="vp8"
        trans=f"/api/media/{item['id']}/transcode?start_ms=500"
        assert request(trans,method="HEAD")[0]==200
        status,headers,converted=request(trans);assert status==200;assert converted[4:8]==b"ftyp"
        target=root/"converted.mp4";target.write_bytes(converted)
        probe=subprocess.run(["ffprobe","-v","error","-select_streams","v:0","-show_entries","stream=codec_name","-of","csv=p=0",str(target)],check=True,capture_output=True,text=True)
        assert probe.stdout.strip()=="h264"
        assert request(f"/api/media/{item['id']}/favorite","PUT",{"favorite":True})[0]==204
        assert json.loads(request("/api/media?view=favorites")[2])["total"]==1
        assert request("/api/collections","POST",{"name":"Smoke playlist","media_ids":[item["id"]]})[0]==204
        assert json.loads(request("/api/collections")[2])[0]["media_ids"]==[item["id"]]
        progress=f"/api/media/{item['id']}/progress"
        assert request(progress,"PUT",{"position_ms":1200,"duration_ms":3000,"completed":False})[0]==200
        assert json.loads(request(progress)[2])["position_ms"]==1200
        assert request("/api/auth/logout","POST")[0]==204
        assert request(path)[0]==401
        print("PASS: real Rust binary/HTTP login, cookie auth, origin guard, scan, streamed byte range, complete VP8 and FFmpeg H.264 conversion, FFprobe inspection, favorites, playlists, resume progress, logout")
    finally:
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait(timeout=10)
