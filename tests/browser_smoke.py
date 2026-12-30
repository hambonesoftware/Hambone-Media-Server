"""Optional Linux browser test: uses only generated media and ephemeral credentials.
Requires ffmpeg, chromium, pexpect and playwright (Python packages) installed.
Run after cargo build --locked, with optional HAMBONE_BIN and CHROMIUM_BIN.
"""
import os
import json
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
from ui_nav import nav
from fixture_art import artwork

ROOT = pathlib.Path(__file__).resolve().parents[1]
binary = pathlib.Path(os.environ.get("HAMBONE_BIN", ROOT / "target/debug/hambone-media-server"))
browser_path = os.environ.get("CHROMIUM_BIN")
def capture(page, name):
    if os.environ.get("HMS_VISUAL_DIR"):
        directory = pathlib.Path(os.environ["HMS_VISUAL_DIR"])
        directory.mkdir(parents=True, exist_ok=True)
        page.screenshot(path=str(directory / (name + ".png")), animations="disabled")
def fit(page):
    assert page.evaluate("()=>document.documentElement.scrollWidth<=window.innerWidth+2"), page.viewport_size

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
    artwork(media/"Synthetic sample-poster.png",200,300)
    artwork(media/"Synthetic sample-fanart.png",640,360)
    artwork(media/"Dual audio source-poster.png",200,300,1)
    artwork(media/"Dual audio source-fanart.png",640,360,1)
    (media / "Fixture photo.png").write_bytes((media/"Synthetic sample-poster.png").read_bytes())
    (media / "Synthetic sample.en.srt").write_text("1\n00:00:00,000 --> 00:00:03,000\nGenerated caption\n",encoding="utf-8")
    (media / "Synthetic sample.nfo").write_text(
        "<movie><title>Synthetic sample</title><year>2026</year><genre>Adventure</genre>"
        "<plot>Our synthetic hero.</plot><mpaa>G</mpaa><director>Fixture Director</director></movie>", encoding="utf-8")
    if os.environ.get("HMS_GROUPS_REQUIRED")=="1":
        for episode in (2,1):
            name=f"Zed Fixture Show S01E{episode:02d}"
            shutil.copyfile(media/"Synthetic sample.webm",media/(name+".webm"))
            (media/(name+".json")).write_text(json.dumps({"title":f"Zed Episode {episode}","series":"Zed Fixture Show","season":1,"episode":episode,"rating":"G"}))
        subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","sine=frequency=440:sample_rate=44100","-t","2",str(media/"Zed Music.mp3")],check=True)
        (media/"Zed Music.json").write_text(json.dumps({"title":"Zed Music","artist":"Zed Artist","album":"Zed Album","rating":"G"}))
        album=media/"Zed Photo Album";album.mkdir()
        artwork(album/"Zed Landscape.png",640,360)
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
            page = browser.new_page(viewport={"width": 1440, "height": 900})
            errors=[];page.on("pageerror",lambda error:errors.append(str(error)))
            page.goto(url)
            capture(page,"desktop-login-1440")
            page.locator("#username").fill("admin")
            page.locator("#password").fill("incorrect")
            page.get_by_role("button", name="Sign in").click()
            page.get_by_text("Invalid credentials or session").wait_for()
            page.locator("#password").fill(password)
            page.get_by_role("button", name="Sign in").click()
            page.get_by_role("heading",name="Your library",exact=True).wait_for()
            nav(page,"#settings-link")
            page.get_by_role("button", name="Scan library").click()
            page.get_by_role("button", name="Scan library").wait_for()
            page.locator("#settings-close").click()
            page.locator("#spotlight").wait_for()
            page.get_by_role("heading", name="Recently added", exact=True).wait_for()
            assert page.locator("#settings-panel").is_hidden()
            expect(page.locator("#home-link")).to_have_attribute("aria-current","page")
            expect(page.locator(".hero-picture")).to_be_visible()
            expect(page.locator("#spotlight h2")).to_have_text("Synthetic sample")
            page.locator(".hero-picture").evaluate("i=>i.decode()")
            assert page.locator(".hero-picture").evaluate("i=>i.naturalWidth===640")
            for width,height in [(1440,900),(768,1024),(390,844)]:
                page.set_viewport_size({"width":width,"height":height});fit(page);page.evaluate("window.scrollTo(0,0)")
                capture(page,f"desktop-home-{width}")
                if width==1440:assert page.locator(".shelf-row").first.bounding_box()["y"]<800
                if width>=768:
                    overflow=page.locator(".site-nav>button,.site-nav summary").evaluate_all("buttons => buttons.filter(b=>b.getClientRects().length&&b.scrollWidth>b.clientWidth+2).map(b=>b.innerText)")
                    assert not overflow,("clipped navigation labels",width,overflow)
                    assert page.locator(".site-nav [aria-current=page]").count()==1
            page.set_viewport_size({"width":1440,"height":900})
            page.keyboard.press("/")
            expect(page.locator("#search")).to_be_focused()
            page.locator("#search").fill("not a fixture")
            page.locator("#search").press("Enter")
            expect(page.get_by_role("heading",name="Nothing found here yet")).to_be_visible()
            page.get_by_role("button",name="Browse all media").click()
            expect(page.locator("#media")).to_have_class("library grid-library")
            page.locator("#home-link").click()
            page.get_by_role("heading",name="Recently added",exact=True).wait_for()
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
            if os.environ.get("HMS_GROUPS_REQUIRED")=="1":
                for facet,expected in [("series",2),("artist",1),("album",1),("photo_album",1),("genre",1)]:
                    groups=page.request.get(url+"/api/groups?facet="+facet).json()
                    assert groups["total"]>0,(facet,groups)
                    match=next((g for g in groups["items"] if "Zed" in g["title"] or facet=="genre" and g["title"]=="Adventure"),None)
                    assert match is not None,(facet,groups)
                    nav(page,f'[data-facet="{facet}"]')
                    page.get_by_role("button",name="Open "+match["title"],exact=True).click()
                    expect(page.locator("#group-title")).to_have_text(match["title"])
                    expect(page.locator("#media article")).to_have_count(expected)
                    if facet=="series":
                        assert page.locator("#media article h3").all_text_contents()==["Zed Episode 1","Zed Episode 2"]
                        capture(page,"desktop-series-1440")
                    page.locator("#group-back").click()
                    expect(page.get_by_role("button",name="Open "+match["title"],exact=True)).to_be_visible()
            page.locator("#all-link").click()
            expect(page.locator("#media")).to_have_class("library grid-library")
            direct_card=page.locator("#media article").filter(has=page.get_by_role("heading",name="Synthetic sample",exact=True))
            direct_card.get_by_role("button",name="Details for Synthetic sample").click()
            detail=page.locator("#media-detail")
            detail.get_by_text("Our synthetic hero.").wait_for()
            detail.get_by_text("Fixture Director",exact=True).wait_for()
            detail.locator(".detail-backdrop img").evaluate("i=>i.decode()")
            capture(page,"desktop-detail-1440")
            assert detail.get_by_role("button",name="Technical info").is_hidden()
            detail.locator("summary").click()
            detail.get_by_role("button",name="Technical info").click()
            expect(page.locator("#technical-dialog")).to_be_visible()
            expect(page.locator("#technical-info")).to_contain_text("vp8")
            page.locator("#technical-close").click()
            direct_card.get_by_role("button",name="Details for Synthetic sample").click()
            detail.get_by_role("button",name="Add to collection").click()
            expect(detail.get_by_role("button",name="✓ In selection")).to_be_disabled()
            page.keyboard.press("Escape")
            expect(detail).to_be_hidden()
            nav(page,"#collections-link")
            page.locator("#collection-name").fill("Fixture collection")
            page.get_by_role("button",name="Save collection").click()
            expect(page.locator("#collection-list")).to_contain_text("Fixture collection · 1 items")
            page.get_by_role("button",name="Edit selection").click()
            expect(page.locator("#collection-selection")).to_contain_text("Synthetic sample")
            assert page.locator("#collection-selection").get_by_role("button",name="Move up").is_disabled()
            capture(page,"desktop-collections-1440")
            page.locator("#settings-close").click()
            direct_card.get_by_role("button",name="Details for Synthetic sample").click()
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
            assert video.locator("track").count()>=1
            assert page.locator("#playback-options").get_attribute("open") is None
            # Pressing Play must start the film, in a player that fills the window.
            until(lambda: video.evaluate("v => !v.paused && v.currentTime > .4"), "Play did not start the video")
            assert page.locator("#player-card").bounding_box()=={"x":0,"y":0,"width":1440,"height":900}
            capture(page,"desktop-player-1440")
            page.keyboard.press("Escape")
            expect(page.locator("#player-card")).to_have_class("player docked")
            until(lambda: not video.evaluate("v => v.paused"), "docking stopped the video")
            page.locator("#home-link").click();page.locator("#spotlight").wait_for()
            expect(page.locator("#player-card")).to_be_visible()
            page.get_by_role("button",name="Expand",exact=True).click()
            expect(page.locator("#player-card")).to_have_class("player")
            video.evaluate("v => {v.currentTime=2.0}")
            until(lambda: video.evaluate("v => v.currentTime") >= 2, "seek did not advance")
            video.evaluate("v => v.pause()")
            items=page.request.get(url+"/api/media").json()["items"]
            direct_id=next(i["id"] for i in items if i["title"]=="Synthetic sample")
            dual_id=next(i["id"] for i in items if i["title"]=="Dual audio source")
            until(lambda: page.request.get(url+f"/api/media/{direct_id}/progress").json()["position_ms"] >= 1000, "progress not saved")
            page.get_by_role("button",name="Close player").click()
            page.locator("#home-link").click()
            page.get_by_role("heading",name="Continue watching",exact=True).wait_for()
            page.locator(".shelf").filter(has=page.get_by_role("heading",name="Continue watching")).get_by_role("button",name="Details for Synthetic sample").click()
            detail.get_by_role("button",name="Resume",exact=True).wait_for()
            expect(detail.get_by_role("button",name="Play from start")).to_be_visible()
            detail.get_by_role("button",name="Close details").click()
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
            page.locator("#audio-stream-label").wait_for(state="attached")
            page.locator("#playback-options>summary").click()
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
            if os.environ.get("HMS_INCREMENTAL_REQUIRED")=="1":
                # Actual fast playback from selected source offset, with fixed quality.
                page.locator("#fast-start").wait_for()
                with page.expect_response(lambda r:r.url.endswith(f"/api/media/{dual_id}/hls") and r.request.method=="POST") as fast:
                    page.locator("#fast-start").click()
                req=fast.value.request.post_data_json
                assert fast.value.status==202 and req["mode"]=="incremental" and req["profile"]=="low"
                page.get_by_text("Fast stream · 360p fixed",exact=False).wait_for(timeout=90000)
                until(lambda:video.evaluate("v=>v.readyState")>=1,"fast-stream metadata",30)
                video.evaluate("v=>v.play()")
                start=video.evaluate("v=>v.currentTime")
                until(lambda:video.evaluate("v=>v.currentTime")>start+.3,"fast-stream playback",30)
                video.evaluate("v=>v.pause()")
                page.locator("#fast-seek").fill("1.2")
                with page.expect_response(lambda r:r.url.endswith(f"/api/media/{dual_id}/hls") and r.request.method=="POST") as jump:
                    page.locator("#fast-jump").click()
                assert jump.value.request.post_data_json["start_ms"]==1200
                page.get_by_text("Fast stream · 360p fixed · starts at 1.2 s").wait_for(timeout=90000)
                with page.expect_response(lambda r:r.url.endswith(f"/api/media/{dual_id}/hls") and r.request.method=="POST") as quality:
                    page.locator("#fast-profile").select_option("high")
                assert quality.value.request.post_data_json["profile"]=="high"
                assert quality.value.request.post_data_json["start_ms"]>=1200
                page.get_by_text("Fast stream · 720p fixed",exact=False).wait_for(timeout=90000)
                assert page.locator("#quality-label").is_hidden()
                page.set_viewport_size({"width":1440,"height":900});fit(page)
                capture(page,"desktop-fast-stream-1440")
                page.get_by_role("button",name="Stop adaptive stream").click()
            page.get_by_role("button",name="Close player").click()
            nav(page,"#settings-link")
            page.locator("#admin-panel summary").click()
            page.locator("#new-username").fill("viewer")
            viewer_password=secrets.token_urlsafe(20)
            page.locator("#new-password").fill(viewer_password)
            page.get_by_role("button",name="Create account").click()
            expect(page.locator("#accounts")).to_contain_text("viewer")
            viewer=browser.new_page()
            viewer.goto(url)
            viewer.locator("#username").fill("viewer");viewer.locator("#password").fill(viewer_password)
            viewer.get_by_role("button",name="Sign in").click()
            nav(viewer,"#settings-link")
            expect(viewer.locator("#admin-panel")).to_be_hidden()
            expect(viewer.locator("#scan")).to_be_hidden()
            assert viewer.request.get(url+"/api/admin/users").status==403
            assert viewer.request.get(url+"/api/media").json()["total"]==0
            nav(viewer,"#logout");viewer.close()
            page.set_viewport_size({"width":1440,"height":900});fit(page)
            capture(page,"desktop-settings-1440")
            nav(page,"#logout")
            page.get_by_role("heading", name="Welcome back.").wait_for()
            assert page.request.get(url+"/api/media").status == 401
            assert not errors,errors
            for id in ["detail-body","technical-info","collection-list","accounts","sessions","media","spotlight","group-title","metadata-heading","browse-caption"]:
                assert page.locator("#"+id).inner_text()=="",id
            browser.close()
        print("PASS: actual loopback HTTP server, local login, scan, posters, spotlight, shelves, media details, responsive layout, progress, playback, selected-audio adaptive stream, logout")
    finally:
        server.terminate()
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait(timeout=10)
