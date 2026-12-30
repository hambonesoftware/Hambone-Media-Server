"""Measure actual user-entrypoint fixture navigation and time to first decoded frame."""
import json, os, pathlib, secrets, socket, subprocess, tempfile, time, urllib.request
import pexpect
from playwright.sync_api import sync_playwright,expect

ROOT=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))
COUNT=128
with tempfile.TemporaryDirectory(prefix="hms-ui-timing-") as td:
    root=pathlib.Path(td);media=root/"media";media.mkdir();data=root/"data"
    first=media/"Fixture 000.webm"
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=320x180:rate=24","-t","3","-c:v","libvpx","-pix_fmt","yuv420p",str(first)],check=True)
    content=first.read_bytes()
    for i in range(COUNT):
        p=media/f"Fixture {i:03d}.webm"
        if i:p.write_bytes(content)
        p.with_suffix(".json").write_text(json.dumps({"title":f"Fixture {i:03d}","genre":"Fixture drama","rating":"G","year":2025}))
    password=secrets.token_urlsafe(24)
    child=pexpect.spawn(str(binary),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(password);child.expect("Confirm password");child.sendline(password);child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    with socket.socket() as s:s.bind(("127.0.0.1",0));port=s.getsockname()[1]
    origin=f"http://127.0.0.1:{port}"
    proc=subprocess.Popen([str(binary),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(100):
            try:
                with urllib.request.urlopen(origin+"/api/health",timeout=1) as r:assert r.status==200
                break
            except OSError:time.sleep(.15)
        else:raise RuntimeError("server not ready")
        with sync_playwright() as p:
            browser=p.chromium.launch(executable_path=os.environ.get("CHROMIUM_BIN"),headless=True,args=["--no-sandbox"])
            seed=browser.new_context()
            assert seed.request.post(origin+"/api/auth/login",data={"username":"admin","password":password},headers={"Origin":origin}).status==200
            assert seed.request.post(origin+"/api/admin/scan",headers={"Origin":origin}).json()["media_count"]==COUNT
            seed.close()
            timings=[]
            for mobile in (False,True):
                ctx=browser.new_context(viewport={"width":390 if mobile else 1440,"height":844 if mobile else 900},is_mobile=mobile,has_touch=mobile)
                page=ctx.new_page();page.goto(origin+("/client/" if mobile else "/"))
                page.locator("#username").fill("admin");page.locator("#password").fill(password)
                t=time.monotonic();page.get_by_role("button",name="Sign in",exact=True).click()
                page.get_by_role("heading",name="Recently added",exact=True).wait_for()
                home=time.monotonic()-t
                if mobile:page.locator("#open-search").tap()
                else:page.keyboard.press("/")
                page.locator("#search").fill("Fixture 127")
                t=time.monotonic();page.locator("#search").press("Enter")
                card=page.locator("#media article").filter(has=page.get_by_role("heading",name="Fixture 127",exact=True))
                expect(card).to_have_count(1);expect(card).to_be_visible()
                search=time.monotonic()-t
                t=time.monotonic()
                if mobile:
                    card.get_by_role("button",name="Details Fixture 127").tap();page.locator("#detail-play").tap()
                else:
                    card.get_by_role("button",name="Play",exact=True).click()
                video=page.locator("#video");expect(video).to_be_visible()
                deadline=time.monotonic()+15
                while time.monotonic()<deadline:
                    if video.evaluate("v=>v.readyState>=2"):break
                    page.wait_for_timeout(50)
                else:raise AssertionError("original video never decoded")
                video.evaluate("v=>v.play()")
                deadline=time.monotonic()+10
                while time.monotonic()<deadline:
                    if video.evaluate("v=>v.currentTime>.2"):break
                    page.wait_for_timeout(50)
                else:raise AssertionError("original video never advanced")
                play=time.monotonic()-t
                assert home<15 and search<5 and play<20,(mobile,home,search,play)
                timings.append(f"{'390px phone' if mobile else '1440px desktop'} home {home:.2f}s search {search:.2f}s playback {play:.2f}s")
                ctx.close()
            browser.close()
        print(f"PASS: {COUNT}-title actual browser timing fixture: "+"; ".join(timings))
    finally:
        proc.terminate()
        try:proc.wait(timeout=10)
        except subprocess.TimeoutExpired:proc.kill();proc.wait()
