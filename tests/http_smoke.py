"""Actual binary + socket, synthetic video only. Requires FFmpeg, FFprobe, pexpect."""
import http.cookiejar
import base64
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
                    "-f","lavfi","-i","anullsrc=r=48000:cl=mono","-f","lavfi","-i","sine=frequency=1000:sample_rate=48000","-map","0:v:0","-map","1:a:0","-map","2:a:0","-t","3","-c:v","libvpx","-c:a","libvorbis","-metadata:s:a:0","language=eng","-metadata:s:a:1","language=spa","-metadata:s:a:1","title=Second track","-pix_fmt","yuv420p",str(source)],check=True)
    (media/"Fixture.en.srt").write_text("1\n00:00:00,100 --> 00:00:02,000\nSynthetic caption\n")
    (media/"Fixture-poster.png").write_bytes(base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X2RgAAAAASUVORK5CYII="))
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
        assert b"<title>Hambone Media | Your cinema</title>" in request("/")[2]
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
        capabilities=json.loads(request("/api/transcode/capabilities")[2]);assert capabilities["configured"] and capabilities["heights"]==[720,1080]
        tech=json.loads(request(f"/api/media/{item['id']}/probe")[2]);assert tech["streams"][0]["codec_name"]=="vp8"
        trans=f"/api/media/{item['id']}/transcode?start_ms=500"
        assert request(trans,method="HEAD")[0]==200
        status,headers,converted=request(trans);assert status==200;assert converted[4:8]==b"ftyp"
        target=root/"converted.mp4";target.write_bytes(converted)
        probe=subprocess.run(["ffprobe","-v","error","-select_streams","v:0","-show_entries","stream=codec_name","-of","csv=p=0",str(target)],check=True,capture_output=True,text=True)
        assert probe.stdout.strip()=="h264"
        assert request(trans+"&height=2160")[0]==400
        code,_,converted_small=request(trans+"&height=1080");assert code==200
        target.write_bytes(converted_small)
        small=json.loads(subprocess.run(["ffprobe","-v","error","-select_streams","v:0","-show_entries","stream=width,height,level","-of","json",str(target)],check=True,capture_output=True,text=True).stdout)["streams"][0]
        assert (small["width"],small["height"],small["level"])==(320,180,40)
        assert request(f"/api/media/{item['id']}/favorite","PUT",{"favorite":True})[0]==204
        assert json.loads(request("/api/media?view=favorites")[2])["total"]==1
        assert request("/api/collections","POST",{"name":"Smoke playlist","media_ids":[item["id"]]})[0]==204
        assert json.loads(request("/api/collections")[2])[0]["media_ids"]==[item["id"]]
        tracks=json.loads(request(f"/api/media/{item['id']}/subtitles")[2]);assert len(tracks)==1
        code,_,captions=request(tracks[0]["url"]);assert code==200 and b"WEBVTT" in captions and b"Synthetic caption" in captions
        assert request(f"/api/media/{item['id']}/artwork")[0]==200
        audio=[s for s in tech["streams"] if s["codec_type"]=="audio"]
        assert len(audio)==2 and audio[1]["tags"]["language"]=="spa"
        def peak(file):
            import array
            samples=array.array("h")
            samples.frombytes(subprocess.check_output(["ffmpeg","-v","error","-i",str(file),"-map","0:a:0","-f","s16le","-"]))
            return max(abs(x) for x in samples)
        code,_,chosen=request(trans+"&audio_stream="+str(audio[1]["index"]));assert code==200
        target.write_bytes(chosen);assert peak(target)>1000
        code,_,default=request(trans);assert code==200
        target.write_bytes(default);assert peak(target)<100
        assert request(trans+"&audio_stream=0")[0]==400
        assert request(trans+"&audio_stream=99999")[0]==400
        assert request(f"/api/media/{item['id']}/hls","POST",{"start_ms":0,"audio_stream":0})[0]==400
        status,_,body=request(f"/api/media/{item['id']}/hls","POST",{"start_ms":0,"audio_stream":audio[1]["index"]});assert status==202
        assert json.loads(body)["audio_stream"]==audio[1]["index"]
        job=json.loads(body)["job_id"];job_path=f"/api/hls/{job}"
        for _ in range(300):
            info=json.loads(request(job_path)[2])
            if info["state"]=="ready":break
            if info["state"]=="failed":raise RuntimeError(info)
            time.sleep(.2)
        else:raise RuntimeError("HLS did not prepare")
        master=request(info["master_url"])[2];assert b"low/index.m3u8" in master and b"high/index.m3u8" in master and b"fullhd/index.m3u8" in master
        for profile in ("low","high","fullhd"):
            code,_,playlist=request(job_path+f"/{profile}/index.m3u8");assert code==200 and b"#EXT-X-ENDLIST" in playlist
            code,_,segment=request(job_path+f"/{profile}/seg_00000.ts");assert code==200 and segment[0]==0x47
            ts=root/f"{profile}.ts";ts.write_bytes(segment);assert peak(ts)>1000
            actual=subprocess.run(["ffprobe","-v","error","-select_streams","v:0","-show_entries","stream=codec_name,width,height,level","-of","json",str(ts)],check=True,capture_output=True,text=True)
            info2=json.loads(actual.stdout)["streams"][0];assert info2["codec_name"]=="h264" and (info2["width"],info2["height"],info2["level"])=={"low":(640,360,31),"high":(1280,720,31),"fullhd":(1920,1080,40)}[profile]
        assert request(job_path+"/low/seg_99999.ts")[0]==404
        # Another valid local account must not read the owning account's cached segments.
        viewer_secret=secrets.token_urlsafe(20)
        assert request("/api/admin/users","POST",{"username":"smoke_viewer","password":viewer_secret,"admin":False})[0]==201
        viewer=urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
        req=urllib.request.Request(url+"/api/auth/login",data=json.dumps({"username":"smoke_viewer","password":viewer_secret}).encode(),headers={"Origin":url,"Content-Type":"application/json"},method="POST")
        with viewer.open(req,timeout=10) as response:assert response.status==200
        try:viewer.open(url+job_path+"/low/seg_00000.ts",timeout=5);raise RuntimeError("cross-account HLS succeeded")
        except urllib.error.HTTPError as e:assert e.code==404
        anonymous=urllib.request.build_opener()
        try:anonymous.open(url+job_path+"/master.m3u8",timeout=5);raise RuntimeError("unauthenticated HLS succeeded")
        except urllib.error.HTTPError as e:assert e.code==401
        assert request(job_path,"DELETE")[0]==204
        assert request(job_path+"/master.m3u8")[0]==404
        embedded=media/"Embedded.mkv"
        subprocess.run(["ffmpeg","-v","error","-i",str(source),"-i",str(media/"Fixture.en.srt"),"-map","0:v:0","-map","1:s:0","-c:v","copy","-c:s","srt",str(embedded)],check=True)
        assert json.loads(request("/api/admin/scan","POST")[2])["media_count"]==2
        embedded_id=json.loads(request("/api/media?q=Embedded")[2])["items"][0]["id"]
        tracks=json.loads(request(f"/api/media/{embedded_id}/embedded-subtitles")[2]);assert len(tracks)==1
        code,_,subtitle=request(tracks[0]["url"]+"?start_ms=500")
        # The dual-audio WebM fixture can shift the remuxed MKV cue by a
        # few milliseconds due to encoder priming/container timebase.
        # Enforce clamping to zero and shifted end time within 10 ms.
        assert code==200 and b"Synthetic caption" in subtitle,subtitle
        import re
        timing=re.search(rb"00:00:00\.000 --> 00:00:01\.(\d{3})",subtitle)
        assert timing and abs(int(timing.group(1))-500)<=10,subtitle
        # Actual full-HD source proves the progressive endpoint retains 1080p.
        fullhd=media/"Full HD.mkv"
        subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=1920x1080:rate=30","-t","1","-threads","2","-c:v","mpeg4",str(fullhd)],check=True)
        assert json.loads(request("/api/admin/scan","POST")[2])["media_count"]==3
        hd_id=json.loads(request("/api/media?q=Full%20HD")[2])["items"][0]["id"]
        status,_,hd=request(f"/api/media/{hd_id}/transcode?height=1080");assert status==200
        target.write_bytes(hd)
        hd_video=json.loads(subprocess.run(["ffprobe","-v","error","-select_streams","v:0","-show_entries","stream=codec_name,width,height,level","-of","json",str(target)],check=True,capture_output=True,text=True).stdout)["streams"][0]
        assert (hd_video["codec_name"],hd_video["width"],hd_video["height"],hd_video["level"])==("h264",1920,1080,40),hd_video
        progress=f"/api/media/{item['id']}/progress"
        assert request(progress,"PUT",{"position_ms":1200,"duration_ms":3000,"completed":False})[0]==200
        assert json.loads(request(progress)[2])["position_ms"]==1200
        assert request("/api/auth/logout","POST")[0]==204
        assert request(path)[0]==401
        print("PASS: real Rust binary/HTTP login, cookie auth, origin guard, scan, streamed byte range, complete VP8/MP4, three real HLS variants and 1080p progressive, subtitle/artwork, FFprobe, favorites/playlists, progress, logout")
    finally:
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait(timeout=10)
