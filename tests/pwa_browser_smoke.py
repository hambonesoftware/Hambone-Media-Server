"""Actual mobile-viewport browser PWA test on loopback (secure context).
TLS chain and trust are separately tested by lan_cert_smoke.py/client_smoke.py.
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
from fixture_art import artwork

ROOT=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))
def capture(page,name):
    if os.environ.get("HMS_VISUAL_DIR"):
        directory=pathlib.Path(os.environ["HMS_VISUAL_DIR"]);directory.mkdir(parents=True,exist_ok=True)
        page.screenshot(path=str(directory/(name+".png")),animations="disabled")
with tempfile.TemporaryDirectory(prefix="hambone-pwa-browser-") as td:
    root=pathlib.Path(td);data=root/"data";media=root/"media";media.mkdir()
    # Known native browser-compatible fixture; all content is generated.
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=320x180:rate=24","-t","6","-c:v","libvpx","-pix_fmt","yuv420p",str(media/"Fixture.webm")],check=True)
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=320x180:rate=24","-f","lavfi","-i","sine=frequency=430:sample_rate=48000","-f","lavfi","-i","sine=frequency=970:sample_rate=48000","-map","0:v:0","-map","1:a:0","-map","2:a:0","-c:v","libvpx","-c:a","libvorbis","-metadata:s:a:1","title=Alternate audio","-t","4",str(media/"Dual Audio.webm")],check=True)
    # Real adjacent poster fixture, not proprietary art.
    artwork(media/"Fixture-poster.png",400,600)
    artwork(media/"Fixture-fanart.png",640,360)
    artwork(media/"Dual Audio-poster.png",400,600,1)
    artwork(media/"Dual Audio-fanart.png",640,360,1)
    (media/"Fixture.json").write_text(json.dumps({"title":"Fixture","year":2020,"summary":"Synthetic cinematic fixture"}))
    shutil.copyfile(media/"Fixture.webm",media/"Example Show (2020) S01E01.webm")
    password=secrets.token_urlsafe(20)
    child=pexpect.spawn(str(binary),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(password);child.expect("Confirm password");child.sendline(password);child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    base=f"http://127.0.0.1:{port}"
    server=subprocess.Popen([str(binary),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port),"--ffmpeg",shutil.which("ffmpeg"),"--ffprobe",shutil.which("ffprobe")],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(150):
            try:
                with urllib.request.urlopen(base+"/api/health",timeout=1) as r:assert r.status==200
                break
            except OSError:time.sleep(.1)
        else:raise RuntimeError("server did not start")
        with sync_playwright() as p:
            browser=p.chromium.launch(executable_path=os.environ.get("CHROMIUM_BIN"),headless=True,args=["--no-sandbox"])
            ctx=browser.new_context(viewport={"width":390,"height":844},is_mobile=True,has_touch=True)
            # Seed the fixture catalog via the verified admin API, not personal media.
            a=ctx.request.post(base+"/api/auth/login",data={"username":"admin","password":password},headers={"Origin":base})
            assert a.status==200
            assert ctx.request.post(base+"/api/admin/scan",headers={"Origin":base}).status==200
            movie_result=ctx.request.get(base+"/api/media?kind=movie&limit=1").json()
            assert movie_result["total"]==2 and len(movie_result["items"])==1
            assert movie_result["items"][0]["kind"]=="movie"
            show_result=ctx.request.get(base+"/api/media?kind=show&limit=1").json()
            assert show_result["total"]==1 and show_result["items"][0]["kind"]=="show"
            assert ctx.request.get(base+"/api/media?kind=photo").json()["total"]==0
            fixture=ctx.request.get(base+"/api/media?q=Fixture").json()["items"][0]
            back=ctx.request.get(base+f"/api/media/{fixture['id']}/backdrop")
            assert back.status==200 and back.body()==(media/"Fixture-fanart.png").read_bytes()
            assert ctx.request.post(base+"/api/auth/logout",headers={"Origin":base}).status==204
            page=ctx.new_page();page.goto(base+"/client/")
            errors=[];page.on("pageerror",lambda error:errors.append(str(error)))
            page.locator("#username").fill("admin");page.locator("#password").fill(password)
            page.get_by_role("button",name="Sign in",exact=True).click()
            page.locator("#hero").wait_for()
            page.get_by_role("heading",name="Recently added",exact=True).wait_for()
            assert page.locator("#hero-title").inner_text()=="Fixture"
            capture(page,"pwa-home-390")
            page.locator(".shelf").filter(has=page.get_by_role("heading",name="Recently added",exact=True)).get_by_role("button",name="View all →").click()
            page.get_by_role("heading",name="Recently added",exact=True).wait_for()
            page.locator("#kind-filter").select_option("show")
            expect(page.locator("#media article.card")).to_have_count(1)
            page.locator("#kind-filter").select_option("movie")
            expect(page.locator("#media article.card")).to_have_count(2)
            page.get_by_role("button",name="Library",exact=True).click()
            if os.environ.get("HMS_GROUPS_REQUIRED")=="1":
                groups=page.request.get(base+"/api/groups?facet=series").json()
                assert groups["total"]>=1
                group=groups["items"][0]
                page.locator("#facet-filter").select_option("series")
                page.get_by_role("button",name="Open "+group["title"],exact=True).click()
                expect(page.locator("#group-title")).to_have_text(group["title"])
                expect(page.locator("#media article.card")).to_have_count(group["count"])
                capture(page,"pwa-series-390")
                page.locator("#group-back").click()
                expect(page.get_by_role("button",name="Open "+group["title"],exact=True)).to_be_visible()
                page.locator("#facet-filter").select_option("")
            card=page.locator("#media article.card").filter(has=page.get_by_role("heading",name="Fixture",exact=True))
            card.wait_for()
            def until(predicate,label,seconds=30):
                deadline=time.monotonic()+seconds
                while time.monotonic()<deadline:
                    if predicate():return
                    time.sleep(.1)
                raise AssertionError(label+str(errors))
            until(lambda:page.evaluate("()=>!!navigator.serviceWorker.controller"),"service worker did not control")
            assert page.evaluate("()=>window.isSecureContext")
            assert page.evaluate("()=>document.documentElement.scrollWidth<=window.innerWidth+1")
            page.locator("#search").fill("Fixture");page.locator("#search").press("Enter")
            until(lambda:page.locator("#media article.card").count()==1,"search did not filter")
            until(lambda:card.locator(".poster img").evaluate("i=>i.complete&&i.naturalWidth===400"),"poster not loaded")
            ratio=card.locator(".poster").evaluate("e=>e.getBoundingClientRect().width/e.getBoundingClientRect().height")
            assert abs(ratio-2/3)<.025,ratio
            card.get_by_role("button",name="Details Fixture").click();page.locator("#detail").wait_for()
            page.locator("#detail-backdrop img").evaluate("i=>i.decode()")
            assert page.locator("#detail-backdrop img").evaluate("i=>i.naturalWidth===640")
            capture(page,"pwa-detail-390")
            page.locator("#detail-add").click()
            page.locator("#close-detail").click()
            page.get_by_role("button",name="Collections").click()
            page.locator("#collection-name").fill("PWA fixture collection")
            page.get_by_role("button",name="Save collection").click()
            page.get_by_text("PWA fixture collection · 1 items").wait_for()
            capture(page,"pwa-collections-390")
            page.get_by_role("button",name="Library",exact=True).click()
            card.get_by_role("button",name="Details Fixture").click()
            page.locator("#detail-play").click()
            video=page.locator("#video")
            until(lambda:video.evaluate("v=>v.readyState")>=1,"native metadata")
            video.evaluate("v=>v.play()");until(lambda:video.evaluate("v=>v.currentTime")>.4,"native playback")
            video.evaluate("v=>{v.currentTime=2}");until(lambda:video.evaluate("v=>v.currentTime")>=2,"seek")
            video.evaluate("v=>v.pause()")
            page.get_by_role("button",name="Close",exact=True).click()
            card.get_by_role("button",name="Details Fixture").click()
            page.locator("#detail-start").wait_for()
            assert "Resume" in page.locator("#detail-play").inner_text()
            page.locator("#detail-favorite").click()
            until(lambda:"Favorited" in page.locator("#detail-favorite").inner_text(),"favorite not set")
            page.locator("#close-detail").click()
            page.get_by_role("button",name="Favorites").click();card.wait_for()
            page.get_by_role("button",name="Library",exact=True).click()
            page.locator("#search").fill("");page.locator("#search").press("Enter")
            dual=page.locator("#media article.card").filter(has=page.get_by_role("heading",name="Dual Audio",exact=True));dual.get_by_role("button",name="Details Dual Audio").click();page.locator("#detail-play").click()
            page.locator("#audio-stream-label").wait_for();page.locator("#audio-stream").select_option("2")
            capture(page,"pwa-player-390")
            with page.expect_response(lambda r:r.url.endswith("/hls") and r.request.method=="POST") as res:
                page.locator("#prepare-hls").click()
            assert res.value.status==202 and res.value.json()["audio_stream"]==2
            until(lambda:"Adaptive HLS" in page.locator("#playback-mode").inner_text(),"HLS readiness",120)
            until(lambda:video.evaluate("v=>v.readyState")>=1,"HLS metadata",30)
            video.evaluate("v=>v.play()");start=video.evaluate("v=>v.currentTime")
            until(lambda:video.evaluate("v=>v.currentTime")>start+.4,"HLS playback")
            if os.environ.get("HMS_INCREMENTAL_REQUIRED")=="1":
                page.locator("#cancel-hls").click()
                page.locator("#fast-start").wait_for()
                with page.expect_response(lambda r:r.url.endswith("/hls") and r.request.method=="POST") as fast:
                    page.locator("#fast-start").click()
                req=fast.value.request.post_data_json
                assert fast.value.status==202 and req["mode"]=="incremental" and req["profile"]=="low"
                until(lambda:"Fast stream · 360p fixed" in page.locator("#playback-mode").inner_text(),"fast-stream readiness",120)
                until(lambda:video.evaluate("v=>v.readyState")>=1,"fast-stream metadata",30)
                video.evaluate("v=>v.play()");start=video.evaluate("v=>v.currentTime")
                until(lambda:video.evaluate("v=>v.currentTime")>start+.3,"fast-stream playback")
                video.evaluate("v=>v.pause()")
                page.locator("#fast-seek").fill(".5")
                with page.expect_response(lambda r:r.url.endswith("/hls") and r.request.method=="POST") as jump:
                    page.locator("#fast-jump").click()
                assert jump.value.request.post_data_json["start_ms"]==500
                until(lambda:"starts at 0.5 s" in page.locator("#playback-mode").inner_text(),"fast-stream jump",120)
                capture(page,"pwa-fast-stream-390")
            page.get_by_role("button",name="Close",exact=True).click()
            cached=page.evaluate("async()=>{const all=[];for(const n of await caches.keys()){for(const r of await(await caches.open(n)).keys())all.push(new URL(r.url).pathname);}return all}")
            assert set(cached)=={"/client/","/client/app.js","/client/style.css","/client/manifest.webmanifest","/client/icon-192.png","/client/icon-512.png","/client/apple-touch-icon.png"},cached
            page.get_by_role("button",name="Sign out").click();page.get_by_role("button",name="Sign in",exact=True).wait_for()
            assert ctx.request.get(base+"/api/media").status==401
            ctx.set_offline(True);page.reload(wait_until="domcontentloaded")
            page.get_by_role("button",name="Sign in",exact=True).wait_for()
            assert page.locator("article.card").count()==0
            assert page.locator("#group-title").inner_text()=="" and page.locator("#subheading").inner_text()==""
            assert page.locator("#photo").get_attribute("alt")==""
            assert not errors,errors
            browser.close()
        print("PASS: cinematic 390px home shelves, real poster ratio/load, details, local login/search/direct/seek/favorite/HLS alternate audio, shell-only cache, offline private-data denial/logout")
    finally:
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait(timeout=10)
