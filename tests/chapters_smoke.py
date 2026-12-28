"""Actual authorized probe: generated chapter, overlap, tagged PQ and PGS fixtures."""
import http.cookiejar
import json
import os
import pathlib
import secrets
import shutil
import socket
import struct
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
import pexpect

ROOT = pathlib.Path(__file__).resolve().parents[1]
BIN = pathlib.Path(os.environ.get("HAMBONE_BIN", ROOT/"target/debug/hambone-media-server"))
FFMPEG,FFPROBE=shutil.which("ffmpeg"),shutil.which("ffprobe")
assert FFMPEG and FFPROBE
def ff(*args):
    subprocess.run([FFMPEG,"-v","error",*map(str,args)],check=True)

with tempfile.TemporaryDirectory(prefix="hambone-chapters-") as tmp:
    root=pathlib.Path(tmp);media=root/"media";media.mkdir();data=root/"data"
    metadata=root/"chapters.ffmetadata"
    metadata.write_text(""";FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=1250
title=Opening
comment=not-allowed-secret-tag
[CHAPTER]
TIMEBASE=1/1000
START=1250
END=2700
title=Second Scene
[CHAPTER]
TIMEBASE=1/1000
START=2700
END=4000
""")
    good=media/"Chaptered.mkv"
    ff("-f","lavfi","-i","testsrc2=size=320x180:rate=25","-f","ffmetadata","-i",metadata,
       "-map","0:v","-map_metadata","1","-map_chapters","1","-t","4","-c:v","libx264",
       "-pix_fmt","yuv420p","-threads","2",good)
    malformed=root/"overlap.ffmetadata"
    malformed.write_text(""";FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=0
END=2500
title=Overlapping A
[CHAPTER]
TIMEBASE=1/1000
START=2000
END=4000
title=Overlapping B
""")
    ff("-i",good,"-f","ffmetadata","-i",malformed,"-map","0:v","-map_chapters","1","-c","copy",media/"Malformed.mkv")
    # Tagged 10-bit test pattern: verifies transfer metadata detection, not mastering or tone mapping.
    ff("-f","lavfi","-i","testsrc2=size=128x72:rate=10,format=yuv420p10le","-t","1",
       "-threads","2","-c:v","libx264","-pix_fmt","yuv420p10le",
       "-x264-params","colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc",
       "-color_trc","smpte2084","-color_primaries","bt2020","-colorspace","bt2020nc",media/"PQ tagged.mp4")
    # A synthetic PGS clear-display composition (no proprietary material). Mux as real PGS
    # stream to verify detection and rejection by the unsupported text extraction endpoint.
    def seg(kind,payload,pts):
        return b"PG"+struct.pack(">IIBH",pts,pts,kind,len(payload))+payload
    pcs=struct.pack(">HHBHBBBB",320,180,0x10,0,0x80,0,0,0)
    pgs=root/"synthetic.sup"
    pgs.write_bytes(seg(0x16,pcs,90000)+seg(0x80,b"",90000))
    ff("-f","lavfi","-i","testsrc2=size=320x180:rate=25","-f","sup","-i",pgs,
       "-map","0:v","-map","1:s","-c:v","libx264","-threads","2","-c:s","copy","-t","3",media/"PGS tagged.mkv")
    (media/"Chaptered.json").write_text(json.dumps({"rating":"G"}))
    admin_pw,user_pw=secrets.token_urlsafe(20),secrets.token_urlsafe(20)
    child=pexpect.spawn(str(BIN),["--data-dir",str(data),"create-user","--username","administrator","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(admin_pw)
    child.expect("Confirm password");child.sendline(admin_pw)
    child.expect("Local user created");child.expect(pexpect.EOF);child.close()
    assert child.exitstatus==0
    with socket.socket() as s:
        s.bind(("127.0.0.1",0));port=s.getsockname()[1]
    url=f"http://127.0.0.1:{port}"
    server=subprocess.Popen([str(BIN),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port),"--ffmpeg",FFMPEG,"--ffprobe",FFPROBE],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    def session():
        return urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
    admin,user,anonymous=session(),session(),session()
    def request(client,path,method="GET",body=None,expected=200):
        headers={"Origin":url}
        payload=None
        if body is not None:
            headers["Content-Type"]="application/json";payload=json.dumps(body).encode()
        try:
            with client.open(urllib.request.Request(url+path,data=payload,headers=headers,method=method),timeout=20) as r:
                status,content=r.status,r.read()
        except urllib.error.HTTPError as e:
            status,content=e.code,e.read()
        assert status==expected,(path,status,expected,content[:200])
        return content
    def j(*args,**kw):return json.loads(request(*args,**kw))
    def login(client,name,pw):request(client,"/api/auth/login","POST",{"username":name,"password":pw})
    try:
        for _ in range(150):
            try:request(admin,"/api/health");break
            except OSError:time.sleep(.1)
        else:raise RuntimeError("server not ready")
        login(admin,"administrator",admin_pw)
        assert j(admin,"/api/admin/scan","POST")["media_count"]==4
        paths={x["title"]:f"/api/media/{x['id']}" for x in j(admin,"/api/media")["items"]}
        path=paths["Chaptered"]+"/probe"
        info=j(admin,path)
        assert info["chapters"]==[
            {"title":"Opening","start_ms":0,"end_ms":1250},
            {"title":"Second Scene","start_ms":1250,"end_ms":2700},
            {"title":"Chapter 3","start_ms":2700,"end_ms":4000}],info
        assert "not-allowed-secret-tag" not in json.dumps(info)
        assert str(root) not in json.dumps(info)
        bad=j(admin,paths["Malformed"]+"/probe")
        assert bad["chapters"]==[] and bad["streams"][0]["codec_type"]=="video"
        pq=j(admin,paths["PQ tagged"]+"/probe")
        assert pq["chapters"]==[]
        assert pq["playback"]["hdr_transfer"]=="pq",pq
        assert isinstance(pq["playback"]["tone_mapping_supported"],bool)
        pgs_info=j(admin,paths["PGS tagged"]+"/probe")
        assert pgs_info["playback"]["bitmap_subtitle_streams"]==[{"index":1,"codec":"hdmv_pgs_subtitle"}]
        assert pgs_info["playback"]["bitmap_subtitles_supported"] is False
        assert j(admin,paths["PGS tagged"]+"/embedded-subtitles")==[]
        request(admin,paths["PGS tagged"]+"/embedded-subtitles/1",expected=404)
        request(anonymous,path,expected=401)
        request(admin,"/api/media/999999/probe",expected=404)
        request(admin,"/api/admin/users","POST",{"username":"child_player","password":user_pw,"admin":False},201)
        account=next(x for x in j(admin,"/api/admin/users") if x["username"]=="child_player")
        access=f"/api/admin/users/{account['id']}/access"
        request(admin,access,"PUT",{"restricted":True,"libraries":[1],"max_rating":0},204)
        login(user,"child_player",user_pw)
        assert j(user,path)["chapters"]==info["chapters"]
        request(user,paths["Malformed"]+"/probe",expected=404)
        request(user,paths["PQ tagged"]+"/probe",expected=404)
        request(admin,access,"PUT",{"restricted":True,"libraries":[],"max_rating":0},204)
        request(user,path,expected=404)
        print("PASS: actual MKV chapters with exact millisecond times/title/fallback; overlapping chapters rejected; unrelated tags/path excluded; tagged PQ and PGS detection only, bitmap text extraction rejected; auth, ratings and revoked ACL")
    finally:
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait()
