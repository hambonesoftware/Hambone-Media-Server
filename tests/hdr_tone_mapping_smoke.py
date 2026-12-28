"""Real HTTP CPU HDR->SDR: 10-bit PQ/HLG synthetic ramps and decoded pixels/tags."""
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
BIN=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))
FFMPEG,FFPROBE=shutil.which("ffmpeg"),shutil.which("ffprobe")
assert FFMPEG and FFPROBE
def checked(*args):
    return subprocess.run(list(map(str,args)),check=True,capture_output=True).stdout
def ff(*args):return checked(FFMPEG,"-v","error",*args)
with tempfile.TemporaryDirectory(prefix="hambone-hdr-") as tmp:
    root=pathlib.Path(tmp);media=root/"media";media.mkdir();data=root/"data"
    def ramp(name,transfer,primaries="bt2020",matrix="bt2020nc"):
        path=media/(name+".mp4")
        ff("-f","lavfi","-i","nullsrc=s=320x180:r=10,format=yuv420p10le,geq=lum='64+876*X/W':cb=512:cr=512",
           "-t","2","-threads","2","-c:v","libx264","-pix_fmt","yuv420p10le","-x264-params",
           f"colorprim={primaries}:transfer={transfer}:colormatrix={matrix}",
           "-color_range","tv","-color_trc",transfer,"-color_primaries",primaries,"-colorspace",matrix,path)
        return path
    fixtures={"PQ ramp":ramp("PQ ramp","smpte2084"),"HLG ramp":ramp("HLG ramp","arib-std-b67"),
              "SDR ramp":ramp("SDR ramp","bt709","bt709","bt709"),
              "Wrong primaries":ramp("Wrong primaries","smpte2084","bt709","bt709")}
    admin_pw=secrets.token_urlsafe(20)
    child=pexpect.spawn(str(BIN),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(admin_pw)
    child.expect("Confirm password");child.sendline(admin_pw)
    child.expect("Local user created");child.expect(pexpect.EOF);child.close()
    assert child.exitstatus==0
    with socket.socket() as s:s.bind(("127.0.0.1",0));port=s.getsockname()[1]
    origin=f"http://127.0.0.1:{port}"
    def session():return urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
    admin=session()
    def req(client,path,method="GET",body=None,expected=200):
        headers={"Origin":origin}
        payload=None
        if body is not None:
            payload=json.dumps(body).encode();headers["Content-Type"]="application/json"
        try:
            with client.open(urllib.request.Request(origin+path,data=payload,headers=headers,method=method),timeout=60) as r:
                status,content=r.status,r.read()
        except urllib.error.HTTPError as e:status,content=e.code,e.read()
        assert status==expected,(path,status,expected,content[:200])
        return content
    def j(*args,**kw):return json.loads(req(*args,**kw))
    def start(ffmpeg,probe=True):
        args=[str(BIN),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port),"--ffmpeg",str(ffmpeg)]
        if probe:args+=["--ffprobe",FFPROBE]
        server=subprocess.Popen(args,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        for _ in range(150):
            try:req(admin,"/api/health");return server
            except OSError:time.sleep(.1)
        server.terminate();raise RuntimeError("server not ready")
    def stop(server):
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait()
    def login():req(admin,"/api/auth/login","POST",{"username":"admin","password":admin_pw})
    def inspect(file):
        return json.loads(checked(FFPROBE,"-v","error","-select_streams","v:0","-show_entries",
          "stream=codec_name,pix_fmt,width,height,color_range,color_transfer,color_primaries,color_space","-of","json",file))["streams"][0]
    server=start(FFMPEG)
    try:
        login()
        caps=j(admin,"/api/transcode/capabilities")
        assert caps["tone_mapping_supported"] is True, "test FFmpeg build needs working zscale + tonemap + CPU H.264"
        assert j(admin,"/api/admin/scan","POST")["media_count"]==4
        paths={x["title"]:f"/api/media/{x['id']}" for x in j(admin,"/api/media")["items"]}
        observed={}
        for name,transfer in [("PQ ramp","pq"),("HLG ramp","hlg")]:
            path=paths[name]
            probe=j(admin,path+"/probe")
            assert probe["playback"]["hdr_transfer"]==transfer and probe["playback"]["tone_mapping_supported"] is True,probe
            assert req(admin,path+"/stream")==fixtures[name].read_bytes(),"direct changed"
            raw=req(admin,path+"/transcode?tone_map=true&height=720")
            mapped=root/(transfer+".mp4");mapped.write_bytes(raw)
            tags=inspect(mapped)
            expected={"codec_name":"h264","pix_fmt":"yuv420p","width":320,"height":180,"color_range":"tv",
                      "color_transfer":"bt709","color_primaries":"bt709","color_space":"bt709"}
            assert tags==expected,tags
            ff("-i",mapped,"-f","null","-") # Decode whole output.
            frame=ff("-i",mapped,"-frames:v","1","-pix_fmt","yuv420p","-f","rawvideo","-")
            assert len(frame)==320*180*3//2
            samples=[frame[90*320+x] for x in (0,32,64,96,128,160,192,224,256,288,319)]
            assert 12<=samples[0]<=24 and 225<=samples[-1]<=245,samples
            assert all(a<=b+2 for a,b in zip(samples,samples[1:])),samples
            assert samples[5]>=145 and samples[5]>samples[2]+50,samples # not merely retag original ramp
            assert all(abs(frame[320*180+k]-128)<=8 for k in (0,100,1000)), "neutral ramp chroma changed"
            observed[transfer]=samples
        assert observed["pq"][5]>observed["hlg"][5]+15,observed
        for name in ("SDR ramp","Wrong primaries"):
            assert j(admin,paths[name]+"/probe")["playback"]["tone_mapping_supported"] is False
            req(admin,paths[name]+"/transcode?tone_map=true",expected=400)
        req(session(),paths["PQ ramp"]+"/transcode?tone_map=true",expected=401)
        req(admin,"/api/media/999999/transcode?tone_map=true",expected=404)
        print("PASS: actual PQ and HLG HTTP tone-map output decoded; limited BT.709, 8-bit H.264, measured grayscale mapping",observed)
        # Simulate missing filter in an explicitly trusted local fixture FFmpeg wrapper.
        # Other invocations delegate unchanged to real FFmpeg; no production script is shipped.
        stop(server)
        missing=root/"missing";missing.mkdir();wrapper=missing/"ffmpeg"
        wrapper.write_text("#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in *tonemap=mobius*) exit 1;; esac; done\nexec "+FFMPEG+" \"$@\"\n");wrapper.chmod(0o700)
        server=start(wrapper)
        assert j(admin,"/api/transcode/capabilities")["tone_mapping_supported"] is False
        assert j(admin,paths["PQ ramp"]+"/probe")["playback"]["tone_mapping_supported"] is False
        req(admin,paths["PQ ramp"]+"/transcode?tone_map=true",expected=503)
        assert req(admin,paths["PQ ramp"]+"/stream")==fixtures["PQ ramp"].read_bytes()
        # Normal conversion still works on SDR when the optional filter is missing.
        fallback=root/"ordinary.mp4";fallback.write_bytes(req(admin,paths["SDR ramp"]+"/transcode"))
        ff("-i",fallback,"-f","null","-")
        print("PASS: startup filter failure disables explicit capability and returns 503; original playback and normal SDR conversion preserved")
    finally:stop(server)
