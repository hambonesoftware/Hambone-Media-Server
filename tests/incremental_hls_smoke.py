"""Real opt-in incremental HLS timing, media decoding, quality, seek, cancellation and ACL tests.
Generated video and diagnostic tones only; never scans a personal library.
"""
import array
import base64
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

ROOT = pathlib.Path(__file__).resolve().parents[1]
BIN = pathlib.Path(os.environ.get("HAMBONE_BIN", ROOT / "target/debug/hambone-media-server"))
FFMPEG = shutil.which("ffmpeg")
FFPROBE = shutil.which("ffprobe")


def checked(*args):
    return subprocess.run(args, check=True, capture_output=True).stdout


def verify_tone(file, expected):
    raw = checked(FFMPEG, "-v", "error", "-i", str(file), "-map", "0:a:0",
                  "-ss", "0.2", "-t", "0.8", "-ac", "1", "-ar", "8000", "-f", "s16le", "-")
    samples = array.array("h", raw)
    assert len(samples) > 4000
    turns = sum(a <= 0 < b for a, b in zip(samples, samples[1:]))
    measured = turns * 8000 / len(samples)
    assert abs(measured - expected) < 35, (file, measured, expected)


with tempfile.TemporaryDirectory(prefix="hambone-incremental-") as td:
    root = pathlib.Path(td)
    media = root / "media"
    media.mkdir()
    data = root / "data"
    source = media / "Multilingual.mkv"
    checked(FFMPEG, "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=24",
            "-f", "lavfi", "-i", "sine=frequency=430:sample_rate=48000",
            "-f", "lavfi", "-i", "sine=frequency=970:sample_rate=48000",
            "-t", "48", "-map", "0:v:0", "-map", "1:a:0", "-map", "2:a:0",
            "-metadata:s:a:0", "language=eng", "-metadata:s:a:1", "language=spa",
            "-metadata:s:a:1", "title=Second diagnostic tone", "-c:v", "mpeg4", "-c:a", "aac",
            str(source))
    for name in ("Family", "Unknown"):
        shutil.copyfile(source, media / f"{name}.mkv")
    (media / "Multilingual.json").write_text(json.dumps({"rating": "PG-13", "title": "Multilingual"}))
    (media / "Family.json").write_text(json.dumps({"rating": "G"}))
    (media / "Multilingual.en.srt").write_text("1\n00:00:00,000 --> 00:00:01,500\nDiagnostic subtitle\n")
    (media / "Multilingual-poster.png").write_bytes(base64.b64decode(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X2RgAAAAASUVORK5CYII="))
    admin_password, family_password = secrets.token_urlsafe(20), secrets.token_urlsafe(20)
    child = pexpect.spawn(str(BIN), ["--data-dir", str(data), "create-user", "--username", "admin_smoke", "--admin"],
                          encoding="utf-8", timeout=30)
    child.expect("Local password"); child.sendline(admin_password)
    child.expect("Confirm password"); child.sendline(admin_password)
    child.expect("Local user created"); child.expect(pexpect.EOF); child.close()
    assert child.exitstatus == 0
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    url = f"http://127.0.0.1:{port}"
    server = subprocess.Popen([str(BIN), "--data-dir", str(data), "serve", "--media-root", str(media),
                               "--port", str(port), "--ffmpeg", FFMPEG, "--ffprobe", FFPROBE],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def session():
        return urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))

    admin, family = session(), session()

    def request(client, path, method="GET", body=None, expected=200):
        headers = {"Origin": url}
        payload = None
        if body is not None:
            payload = json.dumps(body).encode()
            headers["Content-Type"] = "application/json"
        try:
            with client.open(urllib.request.Request(url + path, data=payload, headers=headers, method=method),
                             timeout=35) as res:
                status, content = res.status, res.read()
        except urllib.error.HTTPError as error:
            status, content = error.code, error.read()
        assert status == expected, (method, path, status, expected, content[:400])
        return content

    def j(client, path, method="GET", body=None, expected=200):
        return json.loads(request(client, path, method, body, expected))

    def login(client, name, password):
        request(client, "/api/auth/login", "POST", {"username": name, "password": password})

    try:
        for _ in range(150):
            try:
                request(admin, "/api/health")
                break
            except OSError:
                time.sleep(.1)
        else:
            raise RuntimeError("server did not start")
        login(admin, "admin_smoke", admin_password)
        assert j(admin, "/api/admin/scan", "POST")["media_count"] == 3
        medias = {x["title"]: x["id"] for x in j(admin, "/api/media")["items"]}
        play = "/api/media/" + str(medias["Multilingual"])
        streams = j(admin, play + "/probe")["streams"]
        audio = [x for x in streams if x["codec_type"] == "audio"]
        assert [x["tags"]["language"] for x in audio] == ["eng", "spa"]
        first, second = [x["index"] for x in audio]
        caps = j(admin, "/api/hls/capabilities")
        assert {"prepared-vod","incremental"} <= set(caps["modes"])
        for bad in ({"mode":"unknown"}, {"mode":"incremental","profile":"arbitrary"}, {"profile":"high"}):
            request(admin, play+"/hls", "POST", bad, 400)
        request(admin, "/api/admin/users", "POST", {"username": "family_smoke", "password": family_password, "admin": False}, 201)
        account = next(x for x in j(admin, "/api/admin/users") if x["username"] == "family_smoke")
        access = f"/api/admin/users/{account['id']}/access"
        login(family, "family_smoke", family_password)
        request(admin, access, "PUT", {"restricted": True, "libraries": [1], "max_rating": 2}, 204)

        def start_job(profile, offset=0, audio=second, client=family):
            v=j(client,play+"/hls","POST",{"start_ms":offset,"audio_stream":audio,"mode":"incremental","profile":profile},202)
            assert v["mode"]=="incremental" and v["profile"]==profile and v["start_ms"]==offset
            return "/api/hls/"+v["job_id"]

        def wait_for(client,path,states,timeout=180):
            deadline=time.monotonic()+timeout
            while time.monotonic()<deadline:
                v=j(client,path)
                assert v["state"]!="failed",v
                if v["state"] in states:
                    return v
                time.sleep(.15)
            raise RuntimeError("incremental HLS timeout")

        began=time.monotonic()
        path=start_job("high")
        first_view=wait_for(family,path,{"streaming","ready"})
        assert first_view["state"]=="streaming", "stream did not start incrementally"
        diag=j(admin,"/api/admin/diagnostics")
        assert diag["encoder_active"]>=1 and diag["hls_preparing"]>=1 and diag["ffmpeg_configured"]
        request(family,"/api/admin/diagnostics",expected=403)
        master=request(family,path+"/master.m3u8").decode()
        assert "1280x720" in master and "high/index.m3u8" in master and "low/index.m3u8" not in master
        playlist=request(family,path+"/high/index.m3u8").decode()
        assert "#EXT-X-PLAYLIST-TYPE:EVENT" in playlist and "#EXT-X-ENDLIST" not in playlist
        assert "seg_00000.ts" in playlist
        ts=root/"first.ts"
        ts.write_bytes(request(family,path+"/high/seg_00000.ts"))
        verify_tone(ts,970)
        checked(FFMPEG,"-v","error","-i",str(ts),"-f","null","-")
        first_decoded=time.monotonic()-began
        assert j(family,path)["state"]=="streaming", "encoder already completed before first segment decoded"
        request(family,path+"/low/index.m3u8",expected=404)
        request(family,path+"/high/index.m3u8.tmp",expected=404)
        request(family,path+"/high/seg_09999.ts",expected=404)
        request(admin,path+"/master.m3u8",expected=404)
        request(session(),path+"/master.m3u8",expected=401)
        wait_for(family,path,{"ready"})
        assert j(admin,"/api/admin/diagnostics")["hls_ready"]>=1
        total=time.monotonic()-began
        playlist=request(family,path+"/high/index.m3u8").decode()
        assert "#EXT-X-ENDLIST" in playlist
        full=root/"full"
        full.mkdir()
        (full/"index.m3u8").write_text(playlist)
        segments=[line for line in playlist.splitlines() if line.endswith(".ts")]
        assert 12<=len(segments)<=13 and segments==[f"seg_{i:05d}.ts" for i in range(len(segments))],segments
        assert 47.5<=sum(float(line.split(":")[1].split(",")[0]) for line in playlist.splitlines() if line.startswith("#EXTINF:"))<=48.5
        for name in segments:
            (full/name).write_bytes(request(family,path+"/high/"+name))
        checked(FFMPEG,"-v","error","-protocol_whitelist","file,crypto","-i",str(full/"index.m3u8"),"-f","null","-")
        verify_tone(full/segments[-2],970)
        print(f"PASS: first decoded 720p segment in {first_decoded:.2f}s while encoding; full 48s EVENT finalized at {total:.2f}s; all {len(segments)} HTTP segments decoded")
        request(family,path,"DELETE",expected=204)
        request(family,path,expected=404)

        # Explicit quality/seek/audio switch; no fabricated adaptive ladder.
        path=start_job("low", offset=40000,audio=first)
        wait_for(family,path,{"streaming","ready"})
        assert "640x360" in request(family,path+"/master.m3u8").decode()
        ts=root/"seek.ts"
        ts.write_bytes(request(family,path+"/low/seg_00000.ts"))
        verify_tone(ts,430)
        probe=json.loads(checked(FFPROBE,"-v","error","-show_entries","stream=width,height","-select_streams","v:0","-of","json",str(ts)))
        assert probe["streams"][0]["width"]==640 and probe["streams"][0]["height"]==360
        wait_for(family,path,{"ready"})
        seek_playlist=request(family,path+"/low/index.m3u8").decode()
        assert 7.5<=sum(float(line.split(":")[1].split(",")[0]) for line in seek_playlist.splitlines() if line.startswith("#EXTINF:"))<=8.5
        request(family,path,"DELETE",expected=204)

        # Active encoding cancellation, then slot recovery. The user can restart another job.
        path=start_job("fullhd")
        wait_for(family,path,{"streaming"})
        request(family,path,"DELETE",expected=204)
        request(family,path+"/fullhd/seg_00000.ts",expected=404)
        time.sleep(1)
        path=start_job("high")
        wait_for(family,path,{"streaming"})
        request(admin,access,"PUT",{"restricted":True,"libraries":[1],"max_rating":0},204)
        for endpoint in (path,path+"/master.m3u8",path+"/high/index.m3u8",path+"/high/seg_00000.ts"):
            request(family,endpoint,expected=404)
        request(family,play+"/hls","POST",{"mode":"incremental"},404)
        print("PASS: explicit seek/quality/audio switch, cancellation/slot recovery, per-request owner/authentication/ACL checks and active revocation")

        # Source modification invalidates a cached job instead of serving old segments.
        request(admin,access,"PUT",{"restricted":True,"libraries":[1],"max_rating":2},204)
        time.sleep(1)
        path=start_job("low",offset=40000)
        wait_for(family,path,{"ready"})
        with source.open("ab") as f: f.write(b"changed")
        request(family,path+"/low/seg_00000.ts",expected=404)
        print("PASS: source identity invalidates cached segments")
    finally:
        server.terminate()
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill()
