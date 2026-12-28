"""Real corrupt-media recovery, photo error/slideshow pause and source chapter UI.

Generated WebM with actual Matroska chapter metadata, corrupt allowlisted
extensions and procedural PNGs. Requires integrated chapters, group and
incremental playback backend; no browser API or media error mocks.
"""
import json,os,pathlib,secrets,shutil,socket,subprocess,tempfile,time,urllib.request
import pexpect
from playwright.sync_api import sync_playwright,expect
from fixture_art import artwork
ROOT=pathlib.Path(__file__).resolve().parents[1]
BIN=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))

def eventually(page,condition,label,seconds=20):
    deadline=time.monotonic()+seconds
    while time.monotonic()<deadline:
        if condition():return
        page.wait_for_timeout(100)
    raise AssertionError(label)

def capture(page,name):
    if os.environ.get("HMS_VISUAL_DIR"):
        out=pathlib.Path(os.environ["HMS_VISUAL_DIR"]);out.mkdir(parents=True,exist_ok=True)
        page.screenshot(path=str(out/(name+".png")),animations="disabled")

with tempfile.TemporaryDirectory(prefix="hms-player-recovery-") as td:
    root=pathlib.Path(td);media=root/"media";media.mkdir();data=root/"data"
    meta=root/"chapters.ffmeta";meta.write_text(";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=3000\ntitle=Opening fixture\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=3000\nEND=6000\ntitle=Second fixture\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=6000\nEND=9000\ntitle=Final fixture\n",encoding="utf-8")
    valid=media/"Valid chapter film.webm"
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=320x180:rate=24","-f","ffmetadata","-i",str(meta),"-map","0:v:0","-map_metadata","1","-map_chapters","1","-t","9","-c:v","libvpx","-pix_fmt","yuv420p",str(valid)],check=True)
    valid.with_suffix(".json").write_text(json.dumps({"title":"Valid chapter film","rating":"G","year":2026,"summary":"Original synthetic chapter playback fixture"}))
    artwork(media/"Valid chapter film-poster.png",200,300);artwork(media/"Valid chapter film-fanart.png",640,360)
    broken=media/"Broken video.webm";broken.write_bytes(b"Deliberately not a valid WebM media container.")
    broken.with_suffix(".json").write_text(json.dumps({"title":"Broken video","rating":"G"}))
    gallery=media/"Recovery gallery";gallery.mkdir()
    artwork(gallery/"Photo 1.png",640,360);(gallery/"Photo 2.png").write_bytes(b"Not a valid PNG");artwork(gallery/"Photo 3.png",640,360,1)
    pw=secrets.token_urlsafe(24)
    child=pexpect.spawn(str(BIN),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(pw);child.expect("Confirm password");child.sendline(pw);child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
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
            def sign_in(pg,path):
                pg.goto(base+path);pg.locator("#username").fill("admin");pg.locator("#password").fill(pw);pg.get_by_role("button",name="Sign in",exact=True).click();expect(pg.locator("#dashboard")).to_be_visible()
            def all_desktop(pg):
                pg.locator("#all-link").click();expect(pg.locator("#media")).to_have_class("library grid-library")
            def card(pg,title):
                return pg.locator("#media article").filter(has=pg.get_by_role("heading",name=title,exact=True))
            def options(pg):
                if pg.locator("#playback-options").get_attribute("open") is None:pg.locator("#playback-options summary").click()
            sign_in(desktop,"/")
            desktop.locator("#settings-link").click();desktop.locator("#scan").click()
            eventually(desktop,lambda:desktop.request.get(base+"/api/media").json()["total"]==5,"real fixture media scan")
            valid_id=next(i["id"] for i in desktop.request.get(base+"/api/media").json()["items"] if i["title"]=="Valid chapter film")
            probe=desktop.request.get(base+f"/api/media/{valid_id}/probe").json()
            assert [(c["title"],c["start_ms"],c["end_ms"]) for c in probe["chapters"]]==[("Opening fixture",0,3000),("Second fixture",3000,6000),("Final fixture",6000,9000)]
            desktop.locator("#settings-close").click();all_desktop(desktop)
            card(desktop,"Broken video").get_by_role("button",name="Play",exact=True).click()
            expect(desktop.locator("#player-message")).to_contain_text("Direct playback failed",timeout=20000)
            assert desktop.locator("#video").evaluate("v=>!!v.error")
            assert desktop.locator("#playback-options").get_attribute("open") is not None
            capture(desktop,"desktop-playback-recovery-1440")
            desktop.locator("#close-player").click();all_desktop(desktop)
            card(desktop,"Valid chapter film").get_by_role("button",name="Play",exact=True).click()
            video=desktop.locator("#video");eventually(desktop,lambda:video.evaluate("v=>v.readyState")>=1,"valid original after failure")
            expect(desktop.locator("#player-message")).to_have_text("")
            options(desktop);chapters=desktop.locator("#chapter-list");expect(chapters.get_by_role("button")).to_have_count(3)
            chapters.get_by_role("button",name="0:03 · Second fixture").click()
            eventually(desktop,lambda:abs(video.evaluate("v=>v.currentTime")-3)<.2,"original chapter seek")
            video.evaluate("v=>v.play()");eventually(desktop,lambda:video.evaluate("v=>v.currentTime")>3.3,"valid recovered playback")
            video.evaluate("v=>v.pause()");capture(desktop,"desktop-chapters-1440")
            # Prepared HLS starts at source zero and supports seeking its available range.
            desktop.locator("#prepare-hls").click();expect(desktop.locator("#playback-mode")).to_contain_text("Adaptive HLS",timeout=90000)
            eventually(desktop,lambda:video.evaluate("v=>v.readyState")>=1,"prepared metadata",30)
            expect(desktop.locator("#chapter-note")).to_contain_text("prepared stream")
            chapters.get_by_role("button",name="0:06 · Final fixture").click()
            eventually(desktop,lambda:abs(video.evaluate("v=>v.currentTime")-6)<.35,"prepared chapter seek")
            desktop.locator("#cancel-hls").click();eventually(desktop,lambda:video.evaluate("v=>v.readyState")>=1,"return original",30)
            options(desktop);chapters.get_by_role("button",name="0:00 · Opening fixture").click()
            desktop.locator("#fast-start").click();expect(desktop.locator("#playback-mode")).to_contain_text("Fast stream · 360p fixed",timeout=90000)
            with desktop.expect_response(lambda r:r.url.endswith(f"/api/media/{valid_id}/hls") and r.request.method=="POST") as restart:
                chapters.get_by_role("button",name="0:03 · Second fixture").click()
            assert restart.value.request.post_data_json["mode"]=="incremental"
            assert restart.value.request.post_data_json["start_ms"]==3000
            expect(desktop.locator("#playback-mode")).to_contain_text("starts at 3.0 s",timeout=90000)
            eventually(desktop,lambda:video.evaluate("v=>v.readyState")>=1,"fast chapter stream metadata",30)
            capture(desktop,"desktop-fast-chapter-1440")
            desktop.locator("#close-player").click()
            # Photo error stops a running slideshow; next valid image still works.
            desktop.locator('[data-facet="photo_album"]').click()
            desktop.get_by_role("button",name="Open Recovery gallery",exact=True).click();desktop.locator("#group-play").click()
            expect(desktop.locator("#playing-title")).to_have_text("Photo 1")
            desktop.locator("#photo").evaluate("i=>i.decode()")
            desktop.locator("#slideshow").click()
            expect(desktop.locator("#playing-title")).to_have_text("Photo 2",timeout=8000)
            expect(desktop.locator("#player-message")).to_contain_text("This photo could not be opened")
            expect(desktop.locator("#slideshow")).to_have_attribute("aria-pressed","false")
            desktop.locator("#next-track").click();expect(desktop.locator("#playing-title")).to_have_text("Photo 3")
            desktop.locator("#photo").evaluate("i=>i.decode()");expect(desktop.locator("#player-message")).to_have_text("")
            desktop.locator("#close-player").click()
            # Independent mobile same-origin PWA with touch taps.
            mobile=browser.new_page(viewport={"width":390,"height":844},is_mobile=True,has_touch=True);mobile.on("pageerror",lambda e:errors.append(str(e)))
            sign_in(mobile,"/client/");mobile.get_by_role("button",name="Library",exact=True).tap()
            mobile.get_by_role("button",name="Details Broken video",exact=True).tap();mobile.locator("#detail-play").tap()
            expect(mobile.locator("#player-status")).to_contain_text("Direct playback failed",timeout=20000)
            assert mobile.locator("#video").evaluate("v=>!!v.error")
            capture(mobile,"pwa-playback-recovery-390");mobile.locator("#close-player").tap()
            mobile.get_by_role("button",name="Details Valid chapter film",exact=True).tap();mobile.locator("#detail-play").tap()
            mv=mobile.locator("#video");eventually(mobile,lambda:mv.evaluate("v=>v.readyState")>=1,"mobile original recovery")
            expect(mobile.locator("#player-status")).to_have_text("");options(mobile)
            mchapter=mobile.locator("#chapter-list").get_by_role("button",name="0:03 · Second fixture")
            expect(mchapter).to_be_enabled();assert mchapter.bounding_box()["height"]>=44;mchapter.tap()
            eventually(mobile,lambda:abs(mv.evaluate("v=>v.currentTime")-3)<.2,"mobile chapter seek")
            capture(mobile,"pwa-chapters-390")
            mobile.locator("#close-player").tap()
            mobile.locator("#facet-filter").select_option("photo_album")
            mobile.get_by_role("button",name="Open Recovery gallery",exact=True).tap();mobile.locator("#group-play").tap()
            expect(mobile.locator("#playing-title")).to_have_text("Photo 1")
            mobile.locator("#slideshow").tap();expect(mobile.locator("#playing-title")).to_have_text("Photo 2",timeout=8000)
            expect(mobile.locator("#player-status")).to_contain_text("This photo could not be opened")
            expect(mobile.locator("#slideshow")).to_have_attribute("aria-pressed","false")
            mobile.locator("#next-track").tap();expect(mobile.locator("#playing-title")).to_have_text("Photo 3")
            mobile.locator("#photo").evaluate("i=>i.decode()");mobile.locator("#close-player").tap()
            assert not errors,errors
            browser.close()
        print("PASS: actual corrupt video failure and successful original recovery, real source chapter probe/direct seek, prepared HLS chapter seek, fast HLS absolute chapter restart, corrupt photo pauses slideshow and recovers, touch PWA error/chapter/photo journey")
    finally:
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait(timeout=10)
