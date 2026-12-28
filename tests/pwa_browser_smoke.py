"""Actual mobile-viewport browser PWA test on loopback (secure context).
TLS chain and trust are separately tested by lan_cert_smoke.py/client_smoke.py.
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
from playwright.sync_api import sync_playwright

ROOT=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))
with tempfile.TemporaryDirectory(prefix="hambone-pwa-browser-") as td:
    root=pathlib.Path(td);data=root/"data";media=root/"media";media.mkdir()
    # Known native browser-compatible fixture; all content is generated.
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=320x180:rate=24","-t","6","-c:v","libvpx","-pix_fmt","yuv420p",str(media/"Fixture.webm")],check=True)
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=320x180:rate=24","-f","lavfi","-i","sine=frequency=430:sample_rate=48000","-f","lavfi","-i","sine=frequency=970:sample_rate=48000","-map","0:v:0","-map","1:a:0","-map","2:a:0","-c:v","libvpx","-c:a","libvorbis","-metadata:s:a:1","title=Alternate audio","-t","4",str(media/"Dual Audio.webm")],check=True)
    password=secrets.token_urlsafe(20)
    child=pexpect.spawn(str(binary),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(password);child.expect("Confirm password");child.sendline(password);child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    base=f"http://127.0.0.1:{port}"
    server=subprocess.Popen([str(binary),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port),"--client-dir",str(ROOT/"client"),"--ffmpeg",shutil.which("ffmpeg"),"--ffprobe",shutil.which("ffprobe")],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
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
            assert ctx.request.post(base+"/api/auth/logout",headers={"Origin":base}).status==204
            page=ctx.new_page();page.goto(base+"/client/")
            errors=[];page.on("pageerror",lambda error:errors.append(str(error)))
            page.locator("#username").fill("admin");page.locator("#password").fill(password)
            page.get_by_role("button",name="Sign in",exact=True).click()
            card=page.locator("article.card").filter(has=page.get_by_role("heading",name="Fixture",exact=True))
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
            page.locator("#search").fill("Fixture");page.get_by_role("button",name="Search",exact=True).click()
            until(lambda:page.locator("article.card").count()==1,"search did not filter")
            card.get_by_role("button",name="Play Fixture").click()
            video=page.locator("#video")
            until(lambda:video.evaluate("v=>v.readyState")>=1,"native metadata")
            video.evaluate("v=>v.play()");until(lambda:video.evaluate("v=>v.currentTime")>.4,"native playback")
            video.evaluate("v=>{v.currentTime=2}");until(lambda:video.evaluate("v=>v.currentTime")>=2,"seek")
            video.evaluate("v=>v.pause()")
            page.get_by_role("button",name="Close",exact=True).click()
            card.get_by_role("button",name="Favorite Fixture").click()
            page.get_by_role("button",name="Remove favorite Fixture").wait_for()
            page.get_by_role("button",name="Favorites").click();card.wait_for()
            page.get_by_role("button",name="Browse").click()
            page.locator("#search").fill("");page.get_by_role("button",name="Search",exact=True).click()
            dual=page.locator("article.card").filter(has=page.get_by_role("heading",name="Dual Audio",exact=True));dual.get_by_role("button",name="Play Dual Audio").click()
            page.locator("#audio-stream-label").wait_for();page.locator("#audio-stream").select_option("2")
            with page.expect_response(lambda r:r.url.endswith("/hls") and r.request.method=="POST") as res:
                page.locator("#prepare-hls").click()
            assert res.value.status==202 and res.value.json()["audio_stream"]==2
            until(lambda:"Adaptive HLS" in page.locator("#playback-mode").inner_text(),"HLS readiness",120)
            until(lambda:video.evaluate("v=>v.readyState")>=1,"HLS metadata",30)
            video.evaluate("v=>v.play()");start=video.evaluate("v=>v.currentTime")
            until(lambda:video.evaluate("v=>v.currentTime")>start+.4,"HLS playback")
            page.get_by_role("button",name="Close",exact=True).click()
            cached=page.evaluate("async()=>{const all=[];for(const n of await caches.keys()){for(const r of await(await caches.open(n)).keys())all.push(new URL(r.url).pathname);}return all}")
            assert set(cached)=={"/client/","/client/app.js","/client/style.css","/client/manifest.webmanifest","/client/icon-192.png","/client/icon-512.png","/client/apple-touch-icon.png"},cached
            page.get_by_role("button",name="Sign out").click();page.get_by_role("button",name="Sign in",exact=True).wait_for()
            assert ctx.request.get(base+"/api/media").status==401
            ctx.set_offline(True);page.reload(wait_until="domcontentloaded")
            page.get_by_role("button",name="Sign in",exact=True).wait_for()
            assert page.locator("article.card").count()==0
            assert not errors,errors
            browser.close()
        print("PASS: 390px client, actual local login/search/direct/seek/favorite/HLS alternate audio, shell-only cache, offline private-data denial/logout")
    finally:
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait(timeout=10)
