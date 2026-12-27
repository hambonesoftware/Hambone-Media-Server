"""Independent end-to-end audio selection and fail-closed rating checks.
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


with tempfile.TemporaryDirectory(prefix="hambone-milestone-") as td:
    root = pathlib.Path(td)
    media = root / "media"
    media.mkdir()
    data = root / "data"
    source = media / "Multilingual.mkv"
    checked(FFMPEG, "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=24",
            "-f", "lavfi", "-i", "sine=frequency=430:sample_rate=48000",
            "-f", "lavfi", "-i", "sine=frequency=970:sample_rate=48000",
            "-t", "2", "-map", "0:v:0", "-map", "1:a:0", "-map", "2:a:0",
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
        for idx, frequency in [(first, 430), (second, 970)]:
            out = root / f"audio-{idx}.mp4"
            out.write_bytes(request(admin, play + f"/transcode?audio_stream={idx}"))
            verify_tone(out, frequency)
        request(admin, play + "/transcode?audio_stream=0", expected=400)
        request(admin, play + "/transcode?audio_stream=9999", expected=400)
        request(admin, play + "/hls", "POST", {"start_ms": 0, "audio_stream": 0}, 400)
        request(admin, "/api/admin/users", "POST", {"username": "family_smoke", "password": family_password, "admin": False}, 201)
        account = next(x for x in j(admin, "/api/admin/users") if x["username"] == "family_smoke")
        access = f"/api/admin/users/{account['id']}/access"
        login(family, "family_smoke", family_password)
        # First allow PG-13; get a cached HLS job and persisted user views.
        request(admin, access, "PUT", {"restricted": True, "libraries": [1], "max_rating": 2}, 204)
        allowed = {x["title"] for x in j(family, "/api/media")["items"]}
        assert allowed == {"Family", "Multilingual"}, allowed
        job = j(family, play + "/hls", "POST", {"start_ms": 0, "audio_stream": second}, 202)
        path = "/api/hls/" + job["job_id"]
        for _ in range(400):
            info = j(family, path)
            if info["state"] == "ready":
                break
            assert info["state"] != "failed", info
            time.sleep(.2)
        else:
            raise RuntimeError("HLS not ready")
        for profile in ("low", "high", "fullhd"):
            ts = root / f"{profile}.ts"
            ts.write_bytes(request(family, path + f"/{profile}/seg_00000.ts"))
            verify_tone(ts, 970)
        tracks = j(family, play + "/subtitles")
        assert tracks
        caption = tracks[0]["url"]
        request(family, caption)
        request(family, play + "/artwork")
        request(family, play + "/favorite", "PUT", {"favorite": True}, 204)
        request(family, play + "/progress", "PUT", {"position_ms": 1000, "duration_ms": 2000, "completed": False})
        request(family, "/api/collections", "POST", {"name": "Fixture", "media_ids": [medias["Multilingual"]]}, 204)
        # Tightening rating mid-session must remove all future reads, even cached assets.
        request(admin, access, "PUT", {"restricted": True, "libraries": [1], "max_rating": 0}, 204)
        assert [x["title"] for x in j(family, "/api/media")["items"]] == ["Family"]
        for query in ("view=favorites", "view=continue", "q=Multilingual"):
            assert j(family, "/api/media?" + query)["total"] == 0
        assert j(family, "/api/collections")[0]["media_ids"] == []
        for endpoint in (play, play + "/stream", play + "/probe", play + "/subtitles",
                         play + "/embedded-subtitles", caption, play + "/artwork", play + "/progress",
                         play + f"/transcode?audio_stream={second}", path, path + "/master.m3u8",
                         path + "/low/index.m3u8", path + "/low/seg_00000.ts"):
            request(family, endpoint, expected=404)
        request(family, play + "/hls", "POST", {"start_ms": 0, "audio_stream": second}, 404)
        request(family, play + "/favorite", "PUT", {"favorite": True}, 404)
        request(family, play + "/progress", "PUT", {"position_ms": 1000, "duration_ms": 2000, "completed": False}, 404)
        request(family, "/api/collections", "POST", {"name": "Nope", "media_ids": [medias["Multilingual"]]}, 404)
        request(family, play + "/metadata", "PUT", {"rating": "G"}, 403)
        request(family, access, "PUT", {"restricted": False, "libraries": []}, 403)
        request(admin, play + "/stream")
        print("PASS: actual selected audio tones (progressive and 3 HLS variants), rated and unrated filtering, live privilege reduction and cached asset denial")
    finally:
        server.terminate()
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait(timeout=10)
