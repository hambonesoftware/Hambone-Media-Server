"""Actual loopback browser account/metadata/collection journeys.

The server, authentication, ratings, permissions, sessions, metadata editing
and collection APIs are real. Only the administrative TMDB API endpoints
are intercepted with explicit deterministic browser fixture responses;
no token, remote provider or external requests are used. The Rust/HTTP
provider tests independently exercise the real server's provider entrypoints.
"""
import json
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
from fixture_art import artwork

ROOT=pathlib.Path(__file__).resolve().parents[1]
BIN=pathlib.Path(os.environ.get("HAMBONE_BIN", ROOT/"target/debug/hambone-media-server"))

def capture(page,name):
    if os.environ.get("HMS_VISUAL_DIR"):
        out=pathlib.Path(os.environ["HMS_VISUAL_DIR"]);out.mkdir(parents=True,exist_ok=True)
        page.screenshot(path=str(out/(name+".png")),animations="disabled")

def eventually(page, predicate, label, seconds=15):
    deadline=time.monotonic()+seconds
    while time.monotonic()<deadline:
        if predicate():return
        page.wait_for_timeout(80)
    raise AssertionError(label)

with tempfile.TemporaryDirectory(prefix="hms-family-browser-") as td:
    root=pathlib.Path(td);media=root/"media";media.mkdir();data=root/"data"
    family=media/"Family Film.webm";adult=media/"Adult Film.webm"
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=320x180:rate=24","-t","8","-c:v","libvpx","-pix_fmt","yuv420p",str(family)],check=True)
    shutil.copyfile(family,adult)
    family.with_suffix(".json").write_text(json.dumps({"title":"Family Film","rating":"G","genre":"Adventure","year":2024}))
    adult.with_suffix(".json").write_text(json.dumps({"title":"Adult Film","rating":"R","genre":"Drama","year":2025}))
    for index,path in enumerate([family,adult]):
        artwork(path.with_name(path.stem+"-poster.png"),200,300,index)
        artwork(path.with_name(path.stem+"-fanart.png"),640,360,index)
    (media/"Family Film.en.srt").write_text("1\n00:00:00,000 --> 00:00:05,000\nSynthetic family caption\n",encoding="utf-8")
    admin_pw=secrets.token_urlsafe(24);viewer_pw=secrets.token_urlsafe(24);new_pw=secrets.token_urlsafe(24);adult_pw=secrets.token_urlsafe(24);second_admin_pw=secrets.token_urlsafe(24)
    child=pexpect.spawn(str(BIN),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(admin_pw);child.expect("Confirm password");child.sendline(admin_pw);child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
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
            page=browser.new_page(viewport={"width":1440,"height":900})
            errors=[];page.on("pageerror",lambda e:errors.append(str(e)))
            page.on("dialog",lambda d:d.accept())
            # Explicit provider fixture; no outgoing third-party network call.
            provider={"enabled":False,"configured":False,"provider":"TMDB","attribution":"TMDB fixture"}
            provider_payloads=[];match_requests=[];pending=[];auto_requests=[]
            def fixture_provider(route):
                if route.request.method=="PUT":
                    payload=route.request.post_data_json
                    provider_payloads.append(payload)
                    provider.update(enabled=payload["enabled"],configured=payload["enabled"])
                route.fulfill(status=200,json=provider)
            def fixture_search(route):
                route.fulfill(status=200,json={"query":{"title":"Family Film","year":2024,"kind":"movie"},"candidates":[{"id":101,"title":"Fixture One","year":2024,"overview":"First synthetic match"},{"id":102,"title":"Fixture Two","year":2024,"overview":"Second synthetic match"}]})
            def fixture_match(route):
                match_requests.append(route.request.post_data_json)
                route.fulfill(status=200,json={"matched":True})
            def fixture_auto(route):
                auto_requests.append(route.request.post_data_json);pending.append(route)
            page.route("**/api/admin/metadata/provider",fixture_provider)
            page.route("**/api/admin/media/*/metadata/search",fixture_search)
            page.route("**/api/admin/media/*/metadata/match",fixture_match)
            page.route("**/api/admin/metadata/auto",fixture_auto)
            def login(pg,name,password):
                pg.goto(base);pg.locator("#username").fill(name);pg.locator("#password").fill(password);pg.get_by_role("button",name="Sign in",exact=True).click()
                expect(pg.locator("#dashboard")).to_be_visible()
            def card(pg,title):
                return pg.locator("#media article").filter(has=pg.get_by_role("heading",name=title,exact=True))
            def all_media(pg):
                pg.locator("#all-link").click();expect(pg.locator("#media")).to_have_class("library grid-library")
            login(page,"admin",admin_pw)
            page.locator("#settings-link").click();page.locator("#scan").click()
            eventually(page,lambda:page.request.get(base+"/api/media").json()["total"]==2,"scan")
            page.locator("#settings-close").click();all_media(page)
            family_id=next(x["id"] for x in page.request.get(base+"/api/media").json()["items"] if x["title"]=="Family Film")
            adult_id=next(x["id"] for x in page.request.get(base+"/api/media").json()["items"] if x["title"]=="Adult Film")
            # Real metadata edit through its GUI and database.
            card(page,"Family Film").get_by_role("button",name="Details for Family Film").click()
            detail=page.locator("#media-detail");detail.locator("summary").click()
            detail.get_by_role("button",name="Edit metadata").click()
            page.locator("#metadata-form [name=summary]").fill("Updated locally in the browser fixture")
            page.locator("#metadata-form [name=director]").fill("Synthetic director")
            page.get_by_role("button",name="Save metadata").click()
            eventually(page,lambda:(lambda meta:meta.get("summary")=="Updated locally in the browser fixture" and meta.get("director")=="Synthetic director")(page.request.get(base+f"/api/media/{family_id}").json()["metadata"]),"metadata save")
            expect(page.locator("#metadata-dialog")).to_be_hidden()
            card(page,"Family Film").get_by_role("button",name="Details for Family Film").click();expect(detail).to_contain_text("Synthetic director")
            expect(detail).to_contain_text("Updated locally in the browser fixture")
            detail.get_by_role("button",name="Close details").click()
            # Create a family collection, reorder two real items, persist then play queue.
            for title in ("Family Film","Adult Film"):
                card(page,title).get_by_role("button",name="Details for "+title).click()
                detail.get_by_role("button",name="Add to collection").click();detail.get_by_role("button",name="Close details").click()
            page.locator("#collections-link").click();page.locator("#collection-name").fill("Family fixture queue")
            page.locator("#collection-selection .selection-row").last.get_by_role("button",name="Move up").click()
            page.get_by_role("button",name="Save collection").click()
            row=page.locator("#collection-list .account").filter(has_text="Family fixture queue")
            expect(row).to_be_visible()
            collections=page.request.get(base+"/api/collections").json()
            assert collections[0]["media_ids"]==[adult_id,family_id]
            row.get_by_role("button",name="Play collection").click()
            expect(page.locator("#playing-title")).to_have_text("Adult Film")
            page.locator("#next-track").click()
            expect(page.locator("#playing-title")).to_have_text("Family Film")
            video=page.locator("#video")
            eventually(page,lambda:video.evaluate("v=>v.readyState")>=1,"queue playback metadata")
            assert video.locator("track").count()>=1
            video.evaluate("v=>{for(const track of v.textTracks)track.mode='showing';return v.play();}")
            eventually(page,lambda:video.evaluate("v=>v.currentTime")>.2,"real queue playback")
            page.locator("#close-player").click()
            # Browser conversion selected through advanced playback controls.
            all_media(page);card(page,"Family Film").get_by_role("button",name="Play",exact=True).click()
            page.locator("#playback-options summary").click()
            with page.expect_response(lambda r:r.url.startswith(base+f"/api/media/{family_id}/transcode?") and "height=720" in r.url) as response:
                page.locator("#transcode").click()
            assert response.value.status==200
            eventually(page,lambda:video.evaluate("v=>v.readyState")>=1,"720p conversion metadata",30)
            video.evaluate("v=>v.play()");eventually(page,lambda:video.evaluate("v=>v.currentTime")>.2,"720p conversion playback",30)
            page.locator("#close-player").click()
            page.locator("#collections-link").click();row.get_by_role("button",name="Delete").click()
            expect(row).to_have_count(0)
            assert page.request.get(base+"/api/collections").json()==[]
            # Administrator opts into provider via fixture, sees ambiguity, then stops a
            # pending batch. The browser never receives the fixture credential back.
            page.locator("#settings-link").click() if page.locator("#settings-panel").is_hidden() else None
            if page.locator("#admin-panel").get_attribute("open") is None:page.locator("#admin-panel summary").click()
            expect(page.locator("#provider-panel")).to_be_visible()
            if "encoder_active" in page.request.get(base+"/api/admin/diagnostics").json():
                expect(page.locator("#resource-status")).to_be_visible()
                expect(page.locator("#resource-status")).to_contain_text("Encoder")
                expect(page.locator("#resource-status")).to_contain_text("Adaptive streams")
                expect(page.locator("#resource-status")).to_contain_text("Downloads")
            assert page.locator("#provider-token").get_attribute("type")=="password"
            page.locator("#provider-token").fill("fixture-only-local-token")
            page.get_by_role("button",name="Enable metadata & artwork").click()
            expect(page.locator("#provider-state")).to_have_text("Metadata provider enabled.")
            assert provider_payloads[-1]=={"enabled":True,"token":"fixture-only-local-token"}
            expect(page.locator("#provider-token")).to_have_value("")
            page.locator("#provider-auto").click();eventually(page,lambda:len(pending)==1,"fixture auto request")
            page.locator("#provider-stop").click()
            pending.pop().fulfill(status=200,json={"results":[{"media_id":family_id,"title":"Family Film","status":"ambiguous","candidates":[{"id":102,"title":"Fixture Two","year":2024,"overview":"Ambiguous"}]}],"processed_count":1,"attempted_count":1,"remaining":1,"has_more":True,"provider_error":None})
            expect(page.locator("#provider-progress")).to_contain_text("Stopped")
            assert len(auto_requests)==1
            capture(page,"desktop-provider-review-1440")
            page.locator("#settings-close").click();all_media(page)
            card(page,"Family Film").get_by_role("button",name="Details for Family Film").click();detail.locator("summary").click()
            detail.get_by_role("button",name="Find artwork").click();expect(detail.get_by_text("Fixture One (2024)",exact=True)).to_be_visible()
            expect(detail.get_by_text("Fixture Two (2024)",exact=True)).to_be_visible()
            detail.locator(".account").filter(has_text="Fixture Two").get_by_role("button",name="Approve this match").click()
            expect(detail).to_be_hidden();assert match_requests==[{"tmdb_id":102}]
            page.locator("#settings-link").click();page.get_by_role("button",name="Disable provider").click()
            expect(page.locator("#provider-state")).to_have_text("Metadata provider disabled.")
            assert provider_payloads[-1]=={"enabled":False}
            # Real account creation and restriction. No token or provider fixture is
            # involved in the access, ratings, local sessions or password paths.
            expect(page.locator("#viewer-restricted")).to_be_checked()
            page.locator("#new-username").fill("family-viewer");page.locator("#new-password").fill(viewer_pw)
            with page.expect_request(lambda r:r.url.endswith("/api/admin/users") and r.method=="POST") as create:
                page.get_by_role("button",name="Create account").click()
            payload=create.value.post_data_json
            assert payload["restricted"] is True and payload["libraries"]==[] and payload["max_rating"]==0 and payload["admin"] is False
            account=page.locator("#accounts .account").filter(has_text="family-viewer");expect(account).to_be_visible()
            initial=next(a for a in page.request.get(base+"/api/admin/users").json() if a["username"]=="family-viewer")
            assert initial["restricted"] and initial["libraries"]==[] and initial["max_rating"]==0
            ungranted=browser.new_page();login(ungranted,"family-viewer",viewer_pw);all_media(ungranted)
            expect(ungranted.locator("#media article")).to_have_count(0)
            assert ungranted.request.get(base+"/api/media").json()["total"]==0
            assert ungranted.request.get(base+f"/api/media/{family_id}/stream").status in (403,404)
            ungranted.get_by_role("button",name="Sign out",exact=True).click();expect(ungranted.locator("#login")).to_be_visible()
            assert ungranted.request.get(base+"/api/auth/me").status==401
            ungranted.close()
            # Explicitly selected adult viewer is unrestricted; administrator fields are omitted.
            page.locator("#new-username").fill("adult-viewer");page.locator("#new-password").fill(adult_pw);page.locator("#viewer-unrestricted").check()
            with page.expect_request(lambda r:r.url.endswith("/api/admin/users") and r.method=="POST") as adult_create:
                page.get_by_role("button",name="Create account").click()
            assert adult_create.value.post_data_json["restricted"] is False
            expect(page.locator("#accounts .account").filter(has_text="adult-viewer")).to_be_visible()
            adult=browser.new_page();login(adult,"adult-viewer",adult_pw);all_media(adult)
            expect(card(adult,"Family Film")).to_be_visible();expect(card(adult,"Adult Film")).to_be_visible();adult.get_by_role("button",name="Sign out",exact=True).click();expect(adult.locator("#login")).to_be_visible();adult.close()
            expect(page.locator("#viewer-restricted")).to_be_checked()
            page.locator("#new-username").fill("second-admin");page.locator("#new-password").fill(second_admin_pw);page.locator("#new-admin").check()
            expect(page.locator("#new-viewer-scope")).to_be_hidden()
            with page.expect_request(lambda r:r.url.endswith("/api/admin/users") and r.method=="POST") as admin_create:
                page.get_by_role("button",name="Create account").click()
            assert admin_create.value.post_data_json["admin"] is True and not any(k in admin_create.value.post_data_json for k in ["restricted","libraries","max_rating"])
            expect(page.locator("#accounts .account").filter(has_text="second-admin")).to_contain_text("Administrator")
            expect(page.locator("#viewer-restricted")).to_be_checked()
            account.get_by_role("checkbox",name="Restrict libraries and content ratings").check()
            library_name=page.request.get(base+"/api/libraries").json()[0]["name"]
            account.get_by_role("checkbox",name=library_name,exact=True).check()
            account.get_by_role("combobox").select_option("0")
            account.get_by_role("button",name="Save access").click()
            def restricted():
                records=page.request.get(base+"/api/admin/users").json()
                return next(x for x in records if x["username"]=="family-viewer")["restricted"]
            eventually(page,restricted,"real restrictions")
            capture(page,"desktop-family-permission-1440")
            viewer=browser.new_page(viewport={"width":390,"height":844},has_touch=True,is_mobile=True)
            viewer.on("dialog",lambda d:d.accept())
            login(viewer,"family-viewer",viewer_pw);all_media(viewer)
            expect(card(viewer,"Family Film")).to_be_visible();expect(card(viewer,"Adult Film")).to_have_count(0)
            assert viewer.request.get(base+f"/api/media/{adult_id}/stream").status in (403,404)
            card(viewer,"Family Film").get_by_role("button",name="Details for Family Film").tap()
            expect(viewer.locator("#media-detail")).to_contain_text("Family Film")
            viewer.locator("#detail-x").tap()
            viewer.locator("#settings-link").click()
            expect(viewer.locator("#admin-panel")).to_be_hidden()
            # Create a second family session, revoke that one through session UI,
            # then change password from the current session.
            second=browser.new_page();login(second,"family-viewer",viewer_pw)
            viewer.get_by_text("My signed-in devices",exact=True).click()
            viewer.locator("#sessions-refresh").click()
            eventually(viewer,lambda:viewer.locator("#sessions .account").count()==2,"exactly two actual sessions after explicit initial signout")
            session=viewer.locator("#sessions .account").filter(has_not_text="This session")
            expect(session).to_have_count(1)
            session.get_by_role("button",name="Sign out device").click()
            eventually(viewer,lambda:viewer.locator("#sessions .account").count()==1,"session revoke UI")
            second.locator("#refresh").click();expect(second.locator("#login")).to_be_visible();assert second.request.get(base+"/api/auth/me").status==401
            viewer.get_by_text("My password",exact=True).click()
            viewer.locator("#old-password").fill(viewer_pw);viewer.locator("#change-new-password").fill(new_pw)
            viewer.get_by_role("button",name="Change password & sign out").click()
            expect(viewer.locator("#login")).to_be_visible()
            viewer.locator("#username").fill("family-viewer");viewer.locator("#password").fill(viewer_pw)
            viewer.get_by_role("button",name="Sign in",exact=True).click()
            expect(viewer.locator("#login-status")).to_contain_text("Invalid")
            viewer.locator("#password").fill(new_pw);viewer.get_by_role("button",name="Sign in",exact=True).click()
            expect(viewer.locator("#dashboard")).to_be_visible()
            account.get_by_role("button",name="Revoke sessions").click()
            viewer.locator("#refresh").click();expect(viewer.locator("#login")).to_be_visible()
            second.close();viewer.close()
            assert not errors,errors
            browser.close()
        print("PASS: real browser metadata edit, ordered collection/queue/delete, subtitle track, 720p playback, isolated TMDB provider fixture enable/disable/ambiguity/stop/review, atomic default family denial, explicit adult and admin scope, real family rating/library ACL, touch detail, individual session revocation, password change, administrator session revoke")
    finally:
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait(timeout=10)
