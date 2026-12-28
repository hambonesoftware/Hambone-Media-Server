"""Optional Linux browser test: uses only generated media and ephemeral credentials.
Requires ffmpeg, chromium, pexpect and playwright (Python packages) installed.
Run after cargo build --locked, with optional HAMBONE_BIN and CHROMIUM_BIN.
"""
import os
import pathlib
import secrets
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.request
import pexpect
from playwright.sync_api import sync_playwright, expect

ROOT = pathlib.Path(__file__).resolve().parents[1]
binary = pathlib.Path(os.environ.get("HAMBONE_BIN", ROOT / "target/debug/hambone-media-server"))
browser_path = os.environ.get("CHROMIUM_BIN")

with tempfile.TemporaryDirectory(prefix="hambone-smoke-") as td:
    root = pathlib.Path(td)
    media = root / "media"
    media.mkdir()
    data = root / "data"
    # Keep a known browser-portable direct-play control separate from the multi-track
    # source: Chromium native audio-track handling is container/browser-dependent.
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
                    "testsrc2=size=320x180:rate=24", "-t", "6", "-c:v",
                    "libvpx", "-pix_fmt", "yuv420p", str(media / "Synthetic sample.webm")],check=True)
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
                    "testsrc2=size=320x180:rate=24", "-f","lavfi","-i","anullsrc=r=48000:cl=mono","-f","lavfi","-i","sine=frequency=1000:sample_rate=48000","-map","0:v:0","-map","1:a:0","-map","2:a:0","-c:a","libvorbis","-metadata:s:a:1","title=Alternate audio", "-t", "6", "-c:v",
                    "libvpx", "-pix_fmt", "yuv420p", str(media / "Dual audio source.webm")],
                   check=True)
    # Create a real portrait artwork and local title metadata to exercise the visual design.
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
                    "testsrc2=size=200x300:rate=1", "-frames:v", "1",
                    "-threads", "1", str(media / "Synthetic sample-poster.png")], check=True)
    (media / "Synthetic sample.nfo").write_text(
        "<movie><title>Synthetic sample</title><year>2026</year><genre>Adventure</genre>"
        "<plot>Our synthetic hero.</plot></movie>", encoding="utf-8")
    password = secrets.token_urlsafe(20)
    child = pexpect.spawn(str(binary), ["--data-dir", str(data), "create-user",
                                      "--username", "admin", "--admin"],
                         encoding="utf-8", timeout=30)
    child.expect("Local password")
    child.sendline(password)
    child.expect("Confirm password")
    child.sendline(password)
    child.expect("Local user created")
    child.expect(pexpect.EOF)
    child.close()
    assert child.exitstatus == 0
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    url = f"http://127.0.0.1:{port}"
    server = subprocess.Popen([str(binary), "--data-dir", str(data), "serve",
                               "--media-root", str(media), "--port", str(port), "--ffmpeg",shutil.which("ffmpeg"),"--ffprobe",shutil.which("ffprobe")],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(80):
            try:
                with urllib.request.urlopen(url + "/api/health", timeout=1) as resp:
                    assert resp.status == 200
                break
            except OSError:
                time.sleep(.15)
        else:
            raise RuntimeError("server did not start")
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(executable_path=browser_path, headless=True,
                                                   args=["--no-sandbox"])
            page = browser.new_page(viewport={"width": 1200, "height": 800})
            page.goto(url)
            page.locator("#username").fill("admin")
            page.locator("#password").fill("incorrect")
            page.get_by_role("button", name="Sign in").click()
            page.get_by_text("Invalid credentials or session").wait_for()
            page.locator("#password").fill(password)
            page.get_by_role("button", name="Sign in").click()
            page.get_by_role("heading",name="Your library",exact=True).wait_for()
            page.locator("#settings-link").click()
            page.get_by_role("button", name="Scan library").click()
            page.get_by_role("button", name="Scan library").wait_for()
            page.locator("#settings-close").click()
            page.locator("#spotlight").wait_for()
            page.get_by_role("heading", name="Recently added", exact=True).wait_for()
            assert page.locator("#settings-panel").is_hidden()
            assert page.locator(".shelf-row").first.evaluate("e => getComputedStyle(e).gridAutoFlow") == "column"
            poster = page.locator(".item").filter(has=page.get_by_role("heading",name="Synthetic sample",exact=True)).first.locator(".poster")
            poster.wait_for()
            poster.scroll_into_view_if_needed()
            deadline = time.monotonic() + 10
            while not poster.evaluate("e => e.complete && e.naturalWidth === 200") and time.monotonic() < deadline:
                time.sleep(.1)
            assert poster.evaluate("e => e.naturalWidth === 200 && e.naturalHeight === 300")
            ratio = poster.evaluate("e => e.getBoundingClientRect().width / e.getBoundingClientRect().height")
            assert abs(ratio - 2/3) < .05
            page.locator("#all-link").click()
            expect(page.locator("#media")).to_have_class("library grid-library")
            direct_card=page.locator("#media article").filter(has=page.get_by_role("heading",name="Synthetic sample",exact=True))
            direct_card.get_by_role("button",name="Details for Synthetic sample").click()
            detail=page.locator("#media-detail")
            detail.get_by_text("Our synthetic hero.").wait_for()
            detail.get_by_role("button", name="♡ Favorite", exact=True).click()
            detail.get_by_role("button", name="♥ Favorite", exact=True).wait_for()
            detail.get_by_role("button",name="Close details").click()
            page.locator("#view").select_option("favorites")
            expect(page.locator("#media article")).to_have_count(1)
            page.locator("#media").get_by_role("heading", name="Synthetic sample").wait_for()
            # Regression: no media source is attached while subtitle discovery is pending.
            # The old code set src first and later called video.load(), resetting a started video.
            subtitle_source_states=[]
            def check_subtitle_source(route):
                subtitle_source_states.append(page.locator("#video").get_attribute("src"))
                time.sleep(.5)  # Deliberately hold subtitle discovery open.
                subtitle_source_states.append(page.locator("#video").get_attribute("src"))
                route.continue_()
            page.route("**/api/media/*/embedded-subtitles",check_subtitle_source)
            page.locator("#media").get_by_role("button", name="Play", exact=True).click()
            # Poll from the test process, not page.wait_for_function's eval
            # (the server deliberately prohibits unsafe-eval in CSP).
            video = page.locator("#video")
            def until(predicate, label, seconds=15):
                deadline=time.monotonic()+seconds
                while time.monotonic()<deadline:
                    if predicate(): return
                    time.sleep(.1)
                raise AssertionError(f"{label}: {video.evaluate('v=>({time:v.currentTime,duration:v.duration,ready:v.readyState,paused:v.paused,error:v.error?.message,network:v.networkState})')}")
            until(lambda: video.evaluate("v => v.readyState") >= 1, "video metadata did not load")
            assert subtitle_source_states and all(src is None for src in subtitle_source_states),subtitle_source_states
            video.evaluate("v => v.play()")
            until(lambda: video.evaluate("v => v.currentTime") > .4, "video did not advance")
            video.evaluate("v => {v.currentTime=2.0}")
            until(lambda: video.evaluate("v => v.currentTime") >= 2, "seek did not advance")
            video.evaluate("v => v.pause()")
            items=page.request.get(url+"/api/media").json()["items"]
            direct_id=next(i["id"] for i in items if i["title"]=="Synthetic sample")
            dual_id=next(i["id"] for i in items if i["title"]=="Dual audio source")
            until(lambda: page.request.get(url+f"/api/media/{direct_id}/progress").json()["position_ms"] >= 1000, "progress not saved")
            page.locator("#home-link").click()
            page.get_by_role("heading",name="Continue watching",exact=True).wait_for()
            assert page.locator("progress.watch-progress").count() >= 1
            page.set_viewport_size({"width":390,"height":844})
            assert page.locator("#dashboard").evaluate("e => e.scrollWidth <= e.clientWidth+2")
            page.set_viewport_size({"width":1200,"height":800})
            page.locator("#all-link").click()
            # Exercise server-side track selection on a distinct dual-audio original.
            # Native browser direct playback is not a prerequisite for conversion.
            page.locator("#view").select_option("")
            expect(page.locator("#media")).to_have_class("library grid-library")
            dual_card=page.locator("#media article").filter(has=page.get_by_role("heading",name="Dual audio source",exact=True))
            dual_card.get_by_role("button",name="Play",exact=True).click()
            page.locator("#audio-stream-label").wait_for()
            # Dual-track native playback regression: after subtitle discovery completes,
            # this Chromium/VP8/Vorbis fixture should advance without a second load().
            until(lambda: video.evaluate("v=>v.readyState")>=1,"dual-source metadata did not load")
            video.evaluate("v=>v.play()")
            until(lambda: video.evaluate("v=>v.currentTime")>.4,"dual-source direct video did not advance")
            video.evaluate("v=>v.pause()")
            page.locator("#audio-stream").select_option(value="2")
            assert "Alternate audio" in page.locator("#audio-stream option:checked").inner_text()
            with page.expect_response(lambda r:r.url==url+f"/api/media/{dual_id}/hls" and r.request.method=="POST") as job_response:
                page.get_by_role("button",name="Adaptive stream (360p / 720p / 1080p)").click()
            job=job_response.value
            assert job.status==202 and job.json()["audio_stream"]==2
            assert job.request.post_data_json["audio_stream"]==2
            page.get_by_text("Adaptive HLS · 360p / 720p / 1080p prepared",exact=False).wait_for(timeout=90000)
            until(lambda: video.evaluate("v => v.readyState") >= 1, "adaptive video metadata did not load",30)
            video.evaluate("v => v.play()")
            start=video.evaluate("v=>v.currentTime")
            until(lambda: video.evaluate("v => v.currentTime") > start+.4, "adaptive video did not advance",30)
            assert len(subtitle_source_states)>=6 and all(src is None for src in subtitle_source_states),subtitle_source_states
            page.locator("#quality-label").wait_for()
            assert page.locator("#quality option").count() == 4
            assert sorted(page.locator("#quality option").all_text_contents()) == ["1080p","360p","720p","Auto"]
            page.locator("#quality").select_option(label="1080p")
            page.get_by_role("button",name="Stop adaptive stream").click()
            page.get_by_role("button", name="Sign out").click()
            page.get_by_role("heading", name="Welcome back.").wait_for()
            assert page.request.get(url+"/api/media").status == 401
            browser.close()
        print("PASS: actual loopback HTTP server, local login, scan, posters, spotlight, shelves, media details, responsive layout, progress, playback, selected-audio adaptive stream, logout")
    finally:
        server.terminate()
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait(timeout=10)
