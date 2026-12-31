#!/usr/bin/env python3
"""Posters and details from a loopback stand-in for TMDB, and the three home rows, in a real browser."""
import http.server, json, os, pathlib, re, secrets, shutil, socket, subprocess, tempfile, threading, time, urllib.parse, urllib.request
import pexpect
from playwright.sync_api import expect, sync_playwright
from fixture_art import artwork

binary=pathlib.Path(os.environ.get("HAMBONE_BIN","target/debug/hambone-media-server")).resolve()
browser_path=os.environ.get("CHROMIUM_BIN") or shutil.which("chromium") or shutil.which("google-chrome")
visual=os.environ.get("HMS_VISUAL_DIR")
TOKEN="fixture-read-token-0001"
FILES=["Glass Harbor (2019).mp4","Night Ferry.mp4","Paper Moons (2021) 1080p.mp4","Signal Hill 1984.mp4","The Long Tide (2010).mp4","Twin Rivers (2015).mp4","home clip 7.mp4"]
FILMS={1:("Glass Harbor",2019,40),2:("Night Ferry",1998,900),3:("Paper Moons",2020,70),4:("Signal Hill 1984",2020,300),5:("The Long Tide",2010,80),6:("Twin Rivers",2015,3),7:("Twin Rivers",2015,2),8:("Home Movie",2001,5)}
art={};requests=[];dropped=[];hold=threading.Event();hold.set()


def capture(page,name):
    if visual:
        pathlib.Path(visual).mkdir(parents=True,exist_ok=True)
        page.evaluate("document.fonts.ready.then(()=>{})")
        page.screenshot(path=str(pathlib.Path(visual)/(name+".png")),animations="disabled")


class Tmdb(http.server.BaseHTTPRequestHandler):
    def log_message(self,*_):pass
    def send(self,code,body,mime="application/json"):
        self.send_response(code);self.send_header("Content-Type",mime);self.send_header("Content-Length",str(len(body)));self.end_headers();self.wfile.write(body)
    def do_GET(self):
        url=urllib.parse.urlsplit(self.path);query=dict(urllib.parse.parse_qsl(url.query))
        if url.path.startswith("/t/p/"):
            assert "Authorization" not in self.headers,"the key must never reach the image server"
            name=url.path.split("/")[-1]
            if name=="p1.png" and not dropped:dropped.append(1);return self.send(503,b"","text/plain")
            return self.send(200,art[name],"image/png")
        if self.headers.get("Authorization")!="Bearer "+TOKEN:return self.send(401,b'{"status_code":7}')
        if url.path=="/3/configuration":
            return self.send(200,b'{}')
        if url.path=="/3/search/movie":
            requests.append(query);hold.wait(30);words=re.sub(r"\W","",query["query"].lower())
            found=[{"id":i,"title":t,"release_date":f"{y}-05-01","vote_count":v,"overview":None if i==6 else "A quiet town keeps an old secret."} for i,(t,y,v) in FILMS.items() if words in re.sub(r"\W","",t.lower()) and query.get("year",str(y))==str(y)]
            return self.send(200,json.dumps({"total_pages":1,"results":found}).encode())
        film=int(url.path.split("/")[-1]);t,y,_=FILMS[film]
        self.send(200,json.dumps({"id":film,"title":t,"release_date":f"{y}-05-01","overview":"A quiet town keeps an old secret.","tagline":None,"genres":[{"id":1,"name":"Drama" if film%2 else "Mystery"}],"poster_path":f"/p{film}.png","backdrop_path":f"/b{film}.png"}).encode())


with tempfile.TemporaryDirectory() as tmp:
    root=pathlib.Path(tmp);media=root/"media";media.mkdir();data=root/"data";password=secrets.token_urlsafe(20)
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=s=160x90:r=5","-t","1","-c:v","libx264","-threads","1",str(media/FILES[0])],check=True)
    for name in FILES[1:]:shutil.copyfile(media/FILES[0],media/name)
    for size,letter in (((500,750),"p"),((780,439),"b")):
        for film in FILMS:
            path=root/f"{letter}.png"
            if film<3:artwork(path,*size,film);last=path.read_bytes()
            art[f"{letter}{film}.png"]=last
    fake=http.server.ThreadingHTTPServer(("127.0.0.1",0),Tmdb);threading.Thread(target=fake.serve_forever,daemon=True).start()
    child=pexpect.spawn(str(binary),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    for prompt in ("Local password","Confirm password"):
        child.expect(prompt);child.sendline(password)
    child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    base=f"http://127.0.0.1:{port}"
    server=subprocess.Popen([str(binary),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port)],env={**os.environ,"HAMBONE_TMDB_TEST_PORT":str(fake.server_port)},stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(100):
            try:urllib.request.urlopen(base+"/api/health",timeout=1).close();break
            except OSError:time.sleep(.1)
        else:raise RuntimeError("Server not ready")
        with sync_playwright() as p:
            browser=p.chromium.launch(executable_path=browser_path,headless=True,args=["--no-sandbox"])
            page=browser.new_context(viewport={"width":1440,"height":900}).new_page();errors=[];page.on("pageerror",lambda e:errors.append(str(e)))
            page.goto(base);page.locator("#username").fill("admin");page.locator("#password").fill(password);page.get_by_role("button",name="Sign in",exact=True).click()
            scan=page.locator("#first-scan-actions button")
            page.wait_for_function("()=>!document.querySelector('#spotlight').hidden||document.querySelector('#first-scan-actions button')")
            if scan.count():scan.first.click()
            expect(page.locator("#spotlight h2")).to_be_visible(timeout=20000)

            # A wrong key is refused straight away, in plain words, and nothing is saved.
            page.locator("#menu-you summary").click();page.locator("#artwork-link").click()
            expect(page.locator("#settings-heading")).to_have_text("Posters & details")
            page.locator("#provider-token").fill("wrong-read-token-0001");page.get_by_role("button",name="Save key and download").click()
            expect(page.locator("#provider-state")).to_contain_text("did not accept that key")
            assert page.request.get(base+"/api/admin/metadata/provider").json()["configured"] is False
            assert not requests

            # The right key starts the download by itself, and the page counts along.
            hold.clear()
            page.locator("#provider-token").fill(TOKEN);page.get_by_role("button",name="Save key and download").click()
            expect(page.locator("#artwork-movies")).to_have_text("0 of 7 movies done")
            expect(page.locator("#provider-progress")).to_contain_text("Downloading")
            expect(page.locator("#provider-progress")).to_contain_text("7 still to download")
            capture(page,"desktop-artwork-running-1440")
            # It carries on with the page closed.
            page.goto("about:blank");hold.set()
            for _ in range(100):
                state=page.request.get(base+"/api/admin/metadata/status").json()
                if not state["job"]["running"]:break
                time.sleep(.1)
            assert state["job"]["error"] is None and state["movies"]=={"total":7,"done":5,"attention":2,"waiting":0},state
            titles={x["title"]:x for x in page.request.get(base+"/api/media?limit=50").json()["items"]}
            for title in ("Glass Harbor","Night Ferry","Paper Moons","Signal Hill 1984","The Long Tide"):
                assert titles[title]["metadata_source"]=="tmdb",titles
            # Including the poster whose first download was cut off.
            for title in ("Glass Harbor","Night Ferry"):
                assert page.request.get(base+f"/api/media/{titles[title]['id']}/artwork").status==200,title
            assert dropped
            assert all(set(q)<={"query","year","page","language","include_adult"} for q in requests),requests

            # What is left is explained, and can be settled by hand.
            page.goto(base);page.locator("#menu-you summary").click();page.locator("#artwork-link").click()
            expect(page.locator("#artwork-movies")).to_have_text("5 of 7 movies done")
            expect(page.locator("#artwork-attention-title")).to_have_text("2 titles need your help")
            twins=page.locator("#provider-results .account").filter(has_text="Several titles fit").first
            twins.get_by_role("button",name="Find match").click();twins.get_by_role("button",name="Approve this match").first.click()
            expect(page.locator("#artwork-movies")).to_have_text("6 of 7 movies done")
            clip=page.locator("#provider-results>.account").filter(has_text="home clip 7")
            clip.get_by_role("button",name="Find match").click();expect(clip).to_contain_text("No matching titles found")
            clip.get_by_label("Title").fill("Home Movie");clip.get_by_role("button",name="Search TMDB").click()
            expect(clip.get_by_text("Home Movie (2001)",exact=True)).to_be_visible();capture(page,"desktop-artwork-help-1440")
            clip.get_by_role("button",name="Approve this match").click()
            expect(page.locator("#artwork-movies")).to_have_text("7 of 7 movies done")
            expect(page.locator("#provider-progress")).to_have_text("Everything is up to date.")
            expect(page.locator("#artwork-attention")).to_be_hidden()

            # A film added later is picked up by the next scan with no further clicks.
            FILMS[9]=("Late Arrival",2022,10);art["p9.png"]=art["p1.png"];art["b9.png"]=art["b1.png"]
            shutil.copyfile(media/FILES[0],media/"Late Arrival (2022).mp4")
            assert page.request.post(base+"/api/admin/scan",headers={"Origin":base}).ok
            expect(page.locator("#artwork-movies")).to_have_text("8 of 8 movies done",timeout=15000)

            # Three rows of the viewer's choice, kept by the server.
            page.locator("#settings-close").click()
            shelves=page.locator(".shelf-head h2");expect(shelves.first).to_have_text("Recently added")
            page.get_by_role("button",name="Change these rows").click()
            rows=page.locator(".home-row");expect(rows).to_have_count(3)
            for i,(show,sort) in enumerate((("Movies","Newest release"),("Mystery","Title Z–A"),("All media","Oldest release"))):
                rows.nth(i).get_by_label("Show").select_option(label=show);rows.nth(i).get_by_label("Sorted by").select_option(label=sort)
            capture(page,"desktop-home-rows-1440")
            page.locator("#home-rows").get_by_role("button",name="Save",exact=True).click()
            expect(shelves).to_have_text(["Movies · newest release","Mystery · title Z–A","All media · oldest release"])
            first=page.locator(".shelf").nth(0).locator("article h3").all_text_contents()
            assert first[0]=="Late Arrival" and first[-1]=="Night Ferry",first
            mystery=page.locator(".shelf").nth(1).locator("article h3").all_text_contents()
            assert len(mystery)>=3 and mystery==sorted(mystery,reverse=True) and "Glass Harbor" not in mystery,mystery
            page.evaluate("scrollTo(0,0)");capture(page,"desktop-home-custom-1440")
            page.locator(".shelf").nth(1).get_by_role("button",name="View all").click();expect(page.locator("#group-title")).to_have_text("Mystery")
            page.locator("#home-link").click()
            page.locator(".shelf").nth(2).get_by_role("button",name="View all").click()
            expect(page.locator("#browse-title")).to_have_text("All media · oldest release")
            assert page.locator("#media article h3").first.text_content()=="Night Ferry"
            page.reload();expect(shelves).to_have_text(["Movies · newest release","Mystery · title Z–A","All media · oldest release"])
            bad=page.request.put(base+"/api/home",headers={"Origin":base},data={"rows":[{"show":"movies","sort":"title"}]});assert bad.status==400
            # The phone shows the same rows and the same progress.
            phone=page.context.new_page();phone.set_viewport_size({"width":390,"height":844});phone.on("pageerror",lambda e:errors.append(str(e)))
            phone.goto(base+"/client/");names=phone.locator(".shelf h2")
            expect(names).to_have_text(["Movies · newest release","Mystery · title Z–A","All media · oldest release"])
            phone.locator(".shelf").nth(1).get_by_role("button",name="View all").click();expect(phone.locator("#group-title")).to_have_text("Mystery")
            phone.locator("#menu-you > summary").click();phone.locator("#artwork-link").click()
            expect(phone.locator("#artwork-movies")).to_have_text("8 of 8 movies done")
            assert phone.evaluate("document.documentElement.scrollWidth<=innerWidth");capture(phone,"phone-artwork-390")
            phone.locator("#menu-you > summary").click();phone.locator("[data-view=rows]").click()
            phone.locator(".home-row").nth(0).get_by_label("Sorted by").select_option(label="Title Z–A");capture(phone,"phone-home-rows-390")
            assert phone.evaluate("document.documentElement.scrollWidth<=innerWidth")
            phone.get_by_role("button",name="Save",exact=True).click();expect(names.first).to_have_text("Movies · title Z–A");phone.close()
            page.reload();expect(shelves.first).to_have_text("Movies · title Z–A")
            page.get_by_role("button",name="Change these rows").click();page.get_by_role("button",name="Use standard rows").click()
            expect(shelves.first).to_have_text("Recently added")
            assert not errors,errors
            browser.close()
        print("PASS: key check, automatic background download, live counts, titles without a year, manual search, pickup after a scan and three chosen home rows")
    finally:
        hold.set();server.terminate();server.wait(10);fake.shutdown()
