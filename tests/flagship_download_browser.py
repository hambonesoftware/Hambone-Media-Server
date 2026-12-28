"""Real policy-gated browser attachment downloads on desktop and PWA.

Generated original WAV bytes, browser native download events, no JS blobs,
third-party requests or private browser caches. This checks no false AirPlay
control on Chromium; actual AirPlay receiver/Safari remains physical acceptance.
"""
import json,os,pathlib,secrets,shutil,socket,subprocess,tempfile,time,urllib.request
import pexpect
from playwright.sync_api import sync_playwright,expect
ROOT=pathlib.Path(__file__).resolve().parents[1]
BIN=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))

def eventually(page,condition,label,seconds=15):
    end=time.monotonic()+seconds
    while time.monotonic()<end:
        if condition():return
        page.wait_for_timeout(80)
    raise AssertionError(label)

def capture(page,name):
    if os.environ.get("HMS_VISUAL_DIR"):
        out=pathlib.Path(os.environ["HMS_VISUAL_DIR"]);out.mkdir(parents=True,exist_ok=True)
        page.screenshot(path=str(out/(name+".png")),animations="disabled")

with tempfile.TemporaryDirectory(prefix="hms-download-browser-") as td:
    root=pathlib.Path(td);media=root/"media";media.mkdir();data=root/"data";original=media/"Original tone.wav"
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","sine=frequency=480:sample_rate=44100","-t","4","-c:a","pcm_s16le",str(original)],check=True)
    original.with_suffix(".json").write_text(json.dumps({"title":"Original tone","rating":"G","artist":"Fixture Artist","album":"Fixture Album"}))
    password=secrets.token_urlsafe(24);viewer_pw=secrets.token_urlsafe(24)
    c=pexpect.spawn(str(BIN),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    c.expect("Local password");c.sendline(password);c.expect("Confirm password");c.sendline(password);c.expect("Local user created");c.expect(pexpect.EOF);c.close();assert c.exitstatus==0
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
            desktop=browser.new_page(viewport={"width":1440,"height":900},accept_downloads=True);errors=[]
            desktop.on("pageerror",lambda e:errors.append(str(e)))
            desktop.on("dialog",lambda d:d.accept())
            def all_desktop():
                desktop.locator("#all-link").click();expect(desktop.locator("#media")).to_have_class("library grid-library")
            def sign_in(pg,path,name,pw):
                pg.goto(base+path);pg.locator("#username").fill(name);pg.locator("#password").fill(pw);pg.get_by_role("button",name="Sign in",exact=True).click()
                expect(pg.locator("#dashboard")).to_be_visible()
            sign_in(desktop,"/","admin",password)
            desktop.locator("#settings-link").click();desktop.locator("#scan").click()
            eventually(desktop,lambda:desktop.request.get(base+"/api/media").json()["total"]==1,"scan")
            item=desktop.request.get(base+"/api/media").json()["items"][0]
            assert desktop.request.get(base+"/api/downloads/capabilities").json()["eligible"] is False
            desktop.locator("#settings-close").click();all_desktop()
            desktop.locator("#media.grid-library").get_by_role("button",name="Details for Original tone",exact=True).click()
            detail=desktop.locator("#media-detail");expect(detail.get_by_role("button",name="Download original")).to_have_count(0)
            detail.get_by_role("button",name="Close details").click()
            desktop.locator("#settings-link").click();desktop.locator("#admin-panel summary").click()
            expect(desktop.locator("#download-policy-state")).to_contain_text("disabled")
            desktop.locator("#downloads-enable").click()
            expect(desktop.locator("#download-policy-state")).to_contain_text("Enabled")
            capture(desktop,"desktop-download-policy-1440")
            desktop.locator("#settings-close").click();all_desktop();desktop.locator("#media.grid-library").get_by_role("button",name="Details for Original tone",exact=True).click()
            expect(detail.get_by_role("button",name="Download original")).to_be_visible()
            with desktop.expect_download(timeout=30000) as download_event:detail.get_by_role("button",name="Download original").click()
            dl=download_event.value;assert dl.suggested_filename==f"Hambone-{item['id']}-Original tone.wav",dl.suggested_filename
            saved=root/"desktop-copy.wav";dl.save_as(saved);assert saved.read_bytes()==original.read_bytes()
            detail.get_by_role("button",name="Play",exact=True).click()
            eventually(desktop,lambda:desktop.locator("#video").evaluate("v=>v.readyState")>=1,"real direct audio")
            assert desktop.locator("#airplay-panel").is_hidden(),"Chromium must not claim native AirPlay target"
            desktop.locator("#close-player").click()
            # Actual touch PWA download; no in-app private cache.
            mobile=browser.new_page(viewport={"width":390,"height":844},has_touch=True,is_mobile=True,accept_downloads=True)
            mobile.on("pageerror",lambda e:errors.append(str(e)));mobile.on("dialog",lambda d:d.accept())
            sign_in(mobile,"/client/","admin",password)
            mobile.get_by_role("button",name="Library",exact=True).tap()
            mobile.get_by_role("button",name="Details Original tone",exact=True).tap()
            expect(mobile.locator("#detail-download")).to_be_visible()
            capture(mobile,"pwa-download-detail-390")
            with mobile.expect_download(timeout=30000) as event:mobile.locator("#detail-download").tap()
            md=event.value;mobile_copy=root/"mobile-copy.wav";md.save_as(mobile_copy);assert mobile_copy.read_bytes()==original.read_bytes()
            paths=mobile.evaluate("async()=>{let result=[];for(const key of await caches.keys())for(const req of await(await caches.open(key)).keys())result.push(new URL(req.url).pathname);return result}")
            assert all(path.startswith("/client/") and "/download" not in path and "/api/" not in path for path in paths),paths
            mobile.locator("#close-detail").tap()
            # Restricted viewer may see the allowed title but never receive a download.
            desktop.locator("#settings-link").click()
            if desktop.locator("#admin-panel").get_attribute("open") is None:desktop.locator("#admin-panel summary").click()
            desktop.locator("#new-username").fill("child-viewer");desktop.locator("#new-password").fill(viewer_pw)
            desktop.get_by_role("button",name="Create account").click()
            account=desktop.locator("#accounts .account").filter(has_text="child-viewer");expect(account).to_be_visible()
            initial=next(a for a in desktop.request.get(base+"/api/admin/users").json() if a["username"]=="child-viewer")
            assert initial["restricted"] and initial["libraries"]==[] and initial["max_rating"]==0
            account.get_by_role("checkbox",name="Restrict libraries and content ratings").check()
            lib=desktop.request.get(base+"/api/libraries").json()[0]
            account.get_by_role("checkbox",name=lib["name"],exact=True).check();account.get_by_role("combobox").select_option("0");account.get_by_role("button",name="Save access").click()
            eventually(desktop,lambda:next(a for a in desktop.request.get(base+"/api/admin/users").json() if a["username"]=="child-viewer")["restricted"],"child ACL")
            restricted=browser.new_page(viewport={"width":390,"height":844},has_touch=True,is_mobile=True)
            sign_in(restricted,"/client/","child-viewer",viewer_pw)
            restricted.get_by_role("button",name="Library",exact=True).tap();restricted.get_by_role("button",name="Details Original tone",exact=True).tap()
            expect(restricted.locator("#detail-download")).to_be_hidden()
            assert restricted.request.get(base+f"/api/media/{item['id']}/download").status in (403,404)
            restricted.close()
            desktop.locator("#downloads-disable").click();expect(desktop.locator("#download-policy-state")).to_contain_text("disabled")
            mobile.reload(wait_until="domcontentloaded");expect(mobile.locator("#dashboard")).to_be_visible();mobile.get_by_role("button",name="Library",exact=True).tap();mobile.get_by_role("button",name="Details Original tone",exact=True).tap()
            expect(mobile.locator("#detail-download")).to_be_hidden()
            assert mobile.request.get(base+f"/api/media/{item['id']}/download").status in (403,404)
            # Saved copies remain on the user device, exactly as the warning states.
            assert saved.read_bytes()==original.read_bytes() and mobile_copy.read_bytes()==original.read_bytes()
            assert not errors,errors
            browser.close()
        print("PASS: default-off download policy, explicit desktop/native attachment original bytes, touch PWA download bytes, no private shell cache, restricted viewer denial and policy revocation, downloaded copies remain, no false Chromium AirPlay control")
    finally:
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait(timeout=10)
