"""Real authenticated desktop/PWA music and photo group queue journeys.

Generated WAV tones and procedural PNGs only. Playback is measured through
native media element time and actual HTTP streams, not acoustic output or a
physical phone. Requires the grouped catalog backend.
"""
import json,os,pathlib,secrets,shutil,socket,subprocess,tempfile,time,urllib.request
import pexpect
from playwright.sync_api import sync_playwright,expect
from fixture_art import artwork

ROOT=pathlib.Path(__file__).resolve().parents[1]
BIN=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))

def capture(page,name):
    if os.environ.get("HMS_VISUAL_DIR"):
        out=pathlib.Path(os.environ["HMS_VISUAL_DIR"]);out.mkdir(parents=True,exist_ok=True)
        page.screenshot(path=str(out/(name+".png")),animations="disabled")

def eventually(page,condition,label,seconds=15):
    deadline=time.monotonic()+seconds
    while time.monotonic()<deadline:
        if condition():return
        page.wait_for_timeout(80)
    raise AssertionError(label)

with tempfile.TemporaryDirectory(prefix="hms-media-browser-") as td:
    root=pathlib.Path(td);media=root/"media";media.mkdir();data=root/"data"
    for index,name in enumerate(("Alpha","Beta","Gamma")):
        track=media/(name+".wav")
        subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i",f"sine=frequency={440+index*110}:sample_rate=44100","-t","8","-c:a","pcm_s16le",str(track)],check=True)
        track.with_suffix(".json").write_text(json.dumps({"title":name,"artist":"Fixture Artist","album":"Fixture Album","rating":"G"}))
        artwork(track.with_name(name+"-poster.png"),200,200,index%2)
    gallery=media/"Synthetic gallery";gallery.mkdir()
    for i in range(1,4):
        artwork(gallery/f"Photo {i}.png",640,360,i%2)
    required_duplicates=os.environ.get("HMS_DUPLICATES_REQUIRED")=="1"
    if required_duplicates:
        first=media/"Candidate first.webm"
        subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=160x90:rate=10","-t","1","-c:v","libvpx",str(first)],check=True)
        second=media/"Candidate second.webm";shutil.copyfile(first,second)
        for candidate in (first,second):
            candidate.with_suffix(".json").write_text(json.dumps({"title":"Candidate Film","year":2024,"rating":"G"}))
    password=secrets.token_urlsafe(24)
    child=pexpect.spawn(str(BIN),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(password);child.expect("Confirm password");child.sendline(password);child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    base=f"http://127.0.0.1:{port}"
    server=subprocess.Popen([str(BIN),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port),"--ffmpeg",shutil.which("ffmpeg"),"--ffprobe",shutil.which("ffprobe")],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(100):
            try:
                with urllib.request.urlopen(base+"/api/health",timeout=1) as r:assert r.status==200
                break
            except OSError:time.sleep(.1)
        else:raise RuntimeError("Server not ready")
        with sync_playwright() as p:
            browser=p.chromium.launch(executable_path=os.environ.get("CHROMIUM_BIN"),headless=True,args=["--no-sandbox"])
            desktop=browser.new_page(viewport={"width":1440,"height":900});errors=[]
            desktop.on("pageerror",lambda e:errors.append(str(e)))
            def sign_in(page,path):
                page.goto(base+path);page.locator("#username").fill("admin");page.locator("#password").fill(password);page.get_by_role("button",name="Sign in",exact=True).click();expect(page.locator("#dashboard")).to_be_visible()
            sign_in(desktop,"/")
            desktop.locator("#settings-link").click();desktop.locator("#scan").click()
            eventually(desktop,lambda:desktop.request.get(base+"/api/media").json()["total"]==(8 if required_duplicates else 6),"real music/photo scan")
            desktop.locator("#settings-close").click()
            # Group entrypoints from desktop navigation, then actual browser audio.
            desktop.locator('[data-facet="album"]').click()
            desktop.get_by_role("button",name="Open Fixture Album",exact=True).click()
            expect(desktop.locator("#group-title")).to_have_text("Fixture Album")
            desktop.locator("#group-play").click();expect(desktop.locator("#playing-title")).to_have_text("Alpha")
            player=desktop.locator("#player-card");video=desktop.locator("#video")
            expect(player).to_have_class("card player audio-mode")
            expect(desktop.locator("#audio-cover")).to_be_visible()
            eventually(desktop,lambda:video.evaluate("v=>v.readyState")>=1,"audio metadata")
            video.evaluate("v=>v.play()");eventually(desktop,lambda:video.evaluate("v=>v.currentTime")>.35,"real WAV playback")
            assert video.evaluate("v=>v.videoWidth")==0
            video.evaluate("v=>v.pause()");capture(desktop,"desktop-music-1440")
            expect(desktop.locator("#queue-status")).to_have_text("Queue · 1 of 3")
            desktop.locator("#next-track").click();expect(desktop.locator("#playing-title")).to_have_text("Beta")
            desktop.locator("#prev-track").click();expect(desktop.locator("#playing-title")).to_have_text("Alpha")
            desktop.locator("#shuffle").click();expect(desktop.locator("#shuffle")).to_have_attribute("aria-pressed","true")
            desktop.locator("#next-track").click();eventually(desktop,lambda:desktop.locator("#playing-title").inner_text() in ("Beta","Gamma"),"shuffled next")
            desktop.locator("#shuffle").click();expect(desktop.locator("#shuffle")).to_have_attribute("aria-pressed","false")
            while desktop.locator("#playing-title").inner_text()!="Alpha":
                old=desktop.locator("#playing-title").inner_text();desktop.locator("#prev-track").click()
                eventually(desktop,lambda:desktop.locator("#playing-title").inner_text()!=old,"restore canonical order")
            desktop.locator("#repeat-mode").select_option("all")
            for title in ("Beta","Gamma","Alpha"):
                desktop.locator("#next-track").click();expect(desktop.locator("#playing-title")).to_have_text(title)
            desktop.locator("#repeat-mode").select_option("one")
            eventually(desktop,lambda:video.evaluate("v=>v.readyState")>=1,"repeat metadata")
            video.evaluate("v=>{v.currentTime=v.duration-.1;return v.play();}")
            eventually(desktop,lambda:video.evaluate("v=>v.readyState>=1&&v.currentTime<.8"),"repeat current title")
            expect(desktop.locator("#playing-title")).to_have_text("Alpha")
            desktop.locator("#close-player").click()
            desktop.locator('[data-facet="artist"]').click()
            desktop.get_by_role("button",name="Open Fixture Artist",exact=True).click()
            expect(desktop.locator("#media article")).to_have_count(3)
            # Real decoded PNGs, photo queue, slideshow and explicit pause.
            desktop.locator('[data-facet="photo_album"]').click()
            album_card=desktop.get_by_role("button",name="Open Synthetic gallery",exact=True)
            album_card.scroll_into_view_if_needed();album_art=album_card.locator("img");album_art.evaluate("i=>i.decode()")
            assert album_art.evaluate("i=>i.naturalWidth===640&&i.naturalHeight===360"),"authorized group photo thumbnail"
            album_card.click();desktop.locator("#group-play").click()
            expect(desktop.locator("#playing-title")).to_have_text("Photo 1")
            photo=desktop.locator("#photo");expect(photo).to_be_visible();photo.evaluate("i=>i.decode()")
            assert photo.evaluate("i=>i.naturalWidth===640&&i.naturalHeight===360")
            assert desktop.locator("#playback-options").is_hidden()
            capture(desktop,"desktop-photo-1440")
            desktop.locator("#next-track").click();expect(desktop.locator("#playing-title")).to_have_text("Photo 2")
            desktop.locator("#prev-track").click();expect(desktop.locator("#playing-title")).to_have_text("Photo 1")
            desktop.locator("#slideshow").click();expect(desktop.locator("#slideshow")).to_have_attribute("aria-pressed","true")
            expect(desktop.locator("#playing-title")).to_have_text("Photo 2",timeout=8000)
            desktop.locator("#slideshow").click();expect(desktop.locator("#slideshow")).to_have_attribute("aria-pressed","false")
            desktop.wait_for_timeout(3400);expect(desktop.locator("#playing-title")).to_have_text("Photo 2")
            desktop.locator("#close-player").click();assert desktop.locator("#queue-controls").is_hidden()
            if required_duplicates:
                desktop.locator('[data-facet="duplicates"]').click()
                desktop.get_by_role("button",name="Open Candidate Film",exact=True).click()
                expect(desktop.locator("#media article")).to_have_count(2)
                expect(desktop.locator("#group-play")).to_be_hidden()
                assert first.exists() and second.exists()
                capture(desktop,"desktop-duplicates-1440")
            # Mobile viewport with genuine Playwright touchscreen tap and isolated login.
            mobile=browser.new_page(viewport={"width":390,"height":844},is_mobile=True,has_touch=True)
            mobile.on("pageerror",lambda e:errors.append(str(e)))
            sign_in(mobile,"/client/")
            mobile.get_by_role("button",name="Library",exact=True).tap();mobile.locator("#facet-filter").select_option("artist")
            mobile.get_by_role("button",name="Open Fixture Artist",exact=True).tap()
            mobile.locator("#group-play").tap();expect(mobile.locator("#playing-title")).to_have_text("Alpha")
            expect(mobile.locator("#player-card")).to_have_class("player audio-mode")
            mv=mobile.locator("#video");eventually(mobile,lambda:mv.evaluate("v=>v.readyState")>=1,"mobile audio metadata")
            mv.evaluate("v=>v.play()");eventually(mobile,lambda:mv.evaluate("v=>v.currentTime")>.3,"mobile real audio advancing")
            mv.evaluate("v=>v.pause()");assert mobile.locator("#next-track").bounding_box()["height"]>=44
            capture(mobile,"pwa-music-390")
            mobile.locator("#next-track").tap();expect(mobile.locator("#playing-title")).to_have_text("Beta")
            mobile.locator("#close-player").tap()
            mobile.locator("#facet-filter").select_option("photo_album")
            mobile_album=mobile.get_by_role("button",name="Open Synthetic gallery",exact=True)
            mobile_album.scroll_into_view_if_needed();mobile_art=mobile_album.locator("img");mobile_art.evaluate("i=>i.decode()")
            assert mobile_art.evaluate("i=>i.naturalWidth===640&&i.naturalHeight===360"),"PWA photo album thumbnail"
            mobile_album.tap();mobile.locator("#group-play").tap()
            expect(mobile.locator("#playing-title")).to_have_text("Photo 1");mobile.locator("#photo").evaluate("i=>i.decode()")
            assert mobile.locator("#photo").evaluate("i=>i.naturalWidth===640")
            mobile.locator("#slideshow").tap();expect(mobile.locator("#playing-title")).to_have_text("Photo 2",timeout=8000)
            mobile.locator("#slideshow").tap();capture(mobile,"pwa-photo-390")
            mobile.locator("#close-player").tap();assert mobile.locator("#player-card").is_hidden()
            if required_duplicates:
                mobile.locator("#facet-filter").select_option("duplicates")
                mobile.get_by_role("button",name="Open Candidate Film",exact=True).tap()
                expect(mobile.locator("#media article.card")).to_have_count(2)
                expect(mobile.locator("#group-play")).to_be_hidden()
                capture(mobile,"pwa-duplicates-390")
            assert not errors,errors
            browser.close()
        print("PASS: actual grouped album/artist browsing, decoded WAV playback, queue ordering/previous/next/shuffle/repeat, decoded authorized photo thumbnail / photo album / paused slideshow, touch PWA audio/photo and 44px target")
    finally:
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait(timeout=10)
