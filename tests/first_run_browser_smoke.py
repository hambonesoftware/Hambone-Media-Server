#!/usr/bin/env python3
"""First run in a real browser: sign in, scan, and arrive at a library without visiting Settings."""
import os, pathlib, secrets, shutil, socket, subprocess, tempfile, time, urllib.request
import pexpect
from playwright.sync_api import expect, sync_playwright

binary=pathlib.Path(os.environ.get("HAMBONE_BIN","target/debug/hambone-media-server")).resolve()
browser_path=os.environ.get("CHROMIUM_BIN") or shutil.which("chromium") or shutil.which("google-chrome")
visual=os.environ.get("HMS_VISUAL_DIR")


def capture(page,name):
    if visual:
        pathlib.Path(visual).mkdir(parents=True,exist_ok=True)
        page.evaluate("document.fonts.ready.then(()=>{})")
        page.screenshot(path=str(pathlib.Path(visual)/(name+".png")),animations="disabled")


with tempfile.TemporaryDirectory() as tmp:
    root=pathlib.Path(tmp);media=root/"media";media.mkdir();data=root/"data";password=secrets.token_urlsafe(20)
    child=pexpect.spawn(str(binary),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    for prompt in ("Local password","Confirm password"):
        child.expect(prompt);child.sendline(password)
    child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    url=f"http://127.0.0.1:{port}"
    server=subprocess.Popen([str(binary),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(80):
            try:
                urllib.request.urlopen(url+"/api/health",timeout=1).close();break
            except OSError:time.sleep(.15)
        else:raise RuntimeError("server did not start")
        with sync_playwright() as pw:
            browser=pw.chromium.launch(executable_path=browser_path,headless=True,args=["--no-sandbox"])
            page=browser.new_context(viewport={"width":1440,"height":900}).new_page();errors=[];page.on("pageerror",lambda e:errors.append(str(e)))
            # The setup window opens this address after creating the account.
            page.goto(url+"/#welcome")
            expect(page.locator("#login-title")).to_have_text("Your cinema is ready.")
            expect(page.locator("#login-lead")).to_contain_text("already scanning")
            assert page.evaluate("document.fonts.load('20px \"League Gothic\"').then(f=>f.length)")==1
            capture(page,"first-run-login-1440")
            page.locator("#username").fill("admin");page.locator("#password").fill(password)
            page.get_by_role("button",name="Sign in").click()

            # Nothing scanned yet: one clear action, in the page the viewer lands on.
            title=page.locator("#first-scan-title")
            expect(title).to_have_text("Scan your library")
            capture(page,"first-run-ready-1440")
            page.get_by_role("button",name="Scan now").click()
            expect(title).to_have_text("No media found")
            expect(page.locator("#first-scan-help")).to_contain_text("Add library folder")
            capture(page,"first-run-empty-1440")

            # The phone app offers an administrator the same single action.
            phone=page.context.new_page();phone.set_viewport_size({"width":390,"height":844});phone.on("pageerror",lambda e:errors.append(str(e)))
            phone.goto(url+"/client/");found=phone.locator("#first-scan-title")
            expect(found).to_have_text("No media found")
            phone.get_by_role("button",name="Scan again").click()
            expect(found).to_have_text("No media found")
            assert phone.evaluate("document.documentElement.scrollWidth<=innerWidth")
            capture(phone,"first-run-phone-390");phone.close()

            # A scan the server began by itself is joined and shown live (its progress is simulated here).
            polls=[]
            def running(route):
                polls.append(1);reply=route.fetch();state=reply.json()
                if len(polls)<6:state.update(running=True,found=len(polls)*7)
                route.fulfill(response=reply,json=state)
            page.route("**/api/admin/scan/status",running)
            page.reload()
            expect(title).to_have_text("Building your library")
            expect(page.locator("#first-scan-count")).to_contain_text("titles found so far")
            expect(page.locator("#first-scan-progress")).to_be_visible()
            capture(page,"first-run-scanning-1440")
            page.set_viewport_size({"width":390,"height":844});capture(page,"first-run-scanning-390")
            assert page.evaluate("document.documentElement.scrollWidth<=innerWidth")
            page.set_viewport_size({"width":1440,"height":900})
            expect(title).to_have_text("No media found",timeout=15000)
            page.unroute("**/api/admin/scan/status")

            # Media appears: scanning again leads straight to the library, with no reload.
            for name in ("Harbor Lights","The Long Way Home"):(media/(name+".mp4")).write_bytes(b"\0"*2048)
            page.get_by_role("button",name="Scan again").click()
            expect(page.locator("#spotlight h2")).to_be_visible()
            expect(page.locator("#first-scan")).to_be_hidden()
            expect(page.get_by_role("heading",name="Recently added",exact=True)).to_be_visible()
            expect(page.locator("#status")).to_contain_text("2 titles found")
            capture(page,"first-run-library-1440")
            page.locator(".add-artwork").click()
            expect(page.locator("#provider-token")).to_be_focused()
            state=page.request.get(url+"/api/admin/scan/status").json();assert state["found"]==2 and not state["running"],state

            # An unreadable folder says so, keeps the library, and can be retried.
            media.rename(root/"moved");page.locator("#menu-you summary").click();page.locator("#settings-link").click();page.locator("#scan").click()
            expect(page.locator("#settings-status")).to_contain_text("could not be read")
            assert page.request.get(url+"/api/media").json()["total"]==2
            (root/"moved").rename(media)
            assert not errors,errors
            browser.close()
    finally:
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait()
print("PASS: first sign-in, scan prompt, live progress, empty and unreadable folders, and arrival at a scanned library")
