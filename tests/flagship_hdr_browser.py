"""Real GUI opt-in CPU HDR-to-SDR and actual output decoding, no physical HDR/GPU claim."""
import json,os,pathlib,secrets,shutil,socket,subprocess,tempfile,time,urllib.parse,urllib.request
import pexpect
from playwright.sync_api import sync_playwright,expect
from ui_nav import nav
ROOT=pathlib.Path(__file__).resolve().parents[1]
BIN=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))
FFMPEG,FFPROBE=shutil.which("ffmpeg"),shutil.which("ffprobe")
assert FFMPEG and FFPROBE
def ff(*args):subprocess.run([FFMPEG,"-v","error",*map(str,args)],check=True)
def capture(page,name):
    if os.environ.get("HMS_VISUAL_DIR"):
        out=pathlib.Path(os.environ["HMS_VISUAL_DIR"]);out.mkdir(parents=True,exist_ok=True)
        page.screenshot(path=str(out/(name+".png")),animations="disabled")
def until(page,condition,label,seconds=30):
    end=time.monotonic()+seconds
    while time.monotonic()<end:
        if condition():return
        page.wait_for_timeout(80)
    raise AssertionError(label)
with tempfile.TemporaryDirectory(prefix="hms-hdr-browser-") as td:
    root=pathlib.Path(td);media=root/"media";media.mkdir();data=root/"data"
    def ramp(name,transfer,primaries="bt2020",matrix="bt2020nc"):
        path=media/(name+".mp4")
        ff("-f","lavfi","-i","nullsrc=s=320x180:r=10,format=yuv420p10le,geq=lum='64+876*X/W':cb=512:cr=512",
           "-f","lavfi","-i","sine=frequency=440:sample_rate=48000","-f","lavfi","-i","sine=frequency=880:sample_rate=48000",
           "-map","0:v:0","-map","1:a:0","-map","2:a:0","-t","4","-threads","2","-c:v","libx264","-pix_fmt","yuv420p10le","-x264-params",
           f"colorprim={primaries}:transfer={transfer}:colormatrix={matrix}","-color_range","tv","-color_trc",transfer,"-color_primaries",primaries,"-colorspace",matrix,
           "-c:a","aac","-metadata:s:a:1","title=Alternate fixture audio",path)
        path.with_suffix(".json").write_text(json.dumps({"title":name,"rating":"G","summary":"Synthetic tagged source"}))
    ramp("PQ tagged source","smpte2084");ramp("HLG tagged source","arib-std-b67");ramp("Unsupported primaries","smpte2084","bt709","bt709")
    ff("-f","lavfi","-i","testsrc2=size=320x180:rate=24","-t","4","-c:v","libvpx","-pix_fmt","yuv420p",media/"SDR source.webm")
    pw=secrets.token_urlsafe(24)
    child=pexpect.spawn(str(BIN),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(pw);child.expect("Confirm password");child.sendline(pw);child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    base=f"http://127.0.0.1:{port}"
    server=subprocess.Popen([str(BIN),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port),"--ffmpeg",FFMPEG,"--ffprobe",FFPROBE],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        for _ in range(150):
            try:
                with urllib.request.urlopen(base+"/api/health",timeout=1) as r:assert r.status==200
                break
            except OSError:time.sleep(.1)
        else:raise RuntimeError("Server not ready")
        with sync_playwright() as p:
            browser=p.chromium.launch(executable_path=os.environ.get("CHROMIUM_BIN"),headless=True,args=["--no-sandbox"])
            desktop=browser.new_page(viewport={"width":1440,"height":900});errors=[]
            desktop.on("pageerror",lambda e:errors.append(str(e)))
            def login(pg,path):
                pg.goto(base+path);pg.locator("#username").fill("admin");pg.locator("#password").fill(pw);pg.get_by_role("button",name="Sign in",exact=True).click();expect(pg.locator("#dashboard")).to_be_visible()
            def desktop_play(title):
                desktop.locator("#all-link").click();expect(desktop.locator("#media")).to_have_class("library grid-library")
                desktop.locator("#media article").filter(has=desktop.get_by_role("heading",name=title,exact=True)).get_by_role("button",name="Play",exact=True).click()
                expect(desktop.locator("#playing-title")).to_have_text(title)
                if desktop.locator("#playback-options").get_attribute("open") is None:desktop.locator("#playback-options>summary").click()
            def request_is_tone(r,mid):
                return r.request.method=="GET" and r.url.startswith(base+f"/api/media/{mid}/transcode?") and urllib.parse.parse_qs(urllib.parse.urlparse(r.url).query).get("tone_map")==["true"]
            def query(r):
                assert r.status==200,r.status
                return {k:v[0] for k,v in urllib.parse.parse_qs(urllib.parse.urlparse(r.url).query).items()}
            def decoded_or_error(pg,notice):
                v=pg.locator("#video");until(pg,lambda:v.evaluate("v=>v.readyState>=1||!!v.error"),"actual SDR metadata or native decoder rejection")
                if v.evaluate("v=>!!v.error"):expect(pg.locator(notice)).to_contain_text("HDR-to-SDR conversion could not play");return False
                start=v.evaluate("v=>v.currentTime")
                if not v.evaluate("v=>v.play().then(()=>true).catch(()=>false)"):
                    until(pg,lambda:v.evaluate("v=>!!v.error"),"explicit native decode error");expect(pg.locator(notice)).to_contain_text("HDR-to-SDR conversion could not play");return False
                until(pg,lambda:v.evaluate("(v,start)=>!!v.error||v.currentTime>start+.2",start),"decoded SDR playback")
                if v.evaluate("v=>!!v.error"):expect(pg.locator(notice)).to_contain_text("HDR-to-SDR conversion could not play");return False
                v.evaluate("v=>v.pause()");assert v.evaluate("v=>v.videoWidth")>0;return True
            def verify_output(pg,mid,name):
                response=pg.request.get(base+f"/api/media/{mid}/transcode?height=720&tone_map=true")
                assert response.status==200
                mapped=root/(name+".mp4");mapped.write_bytes(response.body())
                tags=json.loads(subprocess.check_output([FFPROBE,"-v","error","-select_streams","v:0","-show_entries","stream=codec_name,pix_fmt,color_range,color_transfer,color_primaries,color_space","-of","json",str(mapped)],text=True))["streams"][0]
                assert tags=={"codec_name":"h264","pix_fmt":"yuv420p","color_range":"tv","color_space":"bt709","color_transfer":"bt709","color_primaries":"bt709"},tags
                ff("-i",mapped,"-f","null","-")
            login(desktop,"/");nav(desktop,"#settings-link");desktop.locator("#scan").click()
            until(desktop,lambda:desktop.request.get(base+"/api/media").json()["total"]==4,"scan")
            assert desktop.request.get(base+"/api/transcode/capabilities").json()["tone_mapping_supported"] is True
            ids={i["title"]:i["id"] for i in desktop.request.get(base+"/api/media").json()["items"]}
            for title,transfer in [("PQ tagged source","pq"),("HLG tagged source","hlg")]:
                info=desktop.request.get(base+f"/api/media/{ids[title]}/probe").json()["playback"]
                assert info["hdr_transfer"]==transfer and info["tone_mapping_supported"] is True
            assert desktop.request.get(base+f"/api/media/{ids['Unsupported primaries']}/probe").json()["playback"]["tone_mapping_supported"] is False
            desktop.locator("#settings-close").click()
            desktop_play("PQ tagged source")
            expect(desktop.locator("#tone-map-panel")).to_be_visible();expect(desktop.locator("#compatibility-notice")).to_contain_text("Source reports PQ")
            desktop.locator("#audio-stream").select_option("2");desktop.locator("#tone-map-start").scroll_into_view_if_needed();capture(desktop,"desktop-hdr-option-1440")
            with desktop.expect_response(lambda r:request_is_tone(r,ids["PQ tagged source"])) as first:
                desktop.locator("#tone-map-start").click()
            q=query(first.value);assert q["tone_map"]=="true" and q["height"]=="720" and q["audio_stream"]=="2",q
            expect(desktop.locator("#playback-mode")).to_contain_text("HDR to SDR · CPU")
            first_decoded=decoded_or_error(desktop,"#player-message")
            expect(desktop.locator("#transcode")).to_be_hidden()
            desktop.locator("#tone-map-seek").fill("1.0")
            with desktop.expect_response(lambda r:request_is_tone(r,ids["PQ tagged source"])) as seek:
                desktop.locator("#tone-map-seek-btn").click()
            q=query(seek.value);assert q["start_ms"]=="1000" and q["tone_map"]=="true" and q["audio_stream"]=="2"
            expect(desktop.locator("#playback-mode")).to_contain_text("source 1.0 s")
            with desktop.expect_response(lambda r:request_is_tone(r,ids["PQ tagged source"])) as quality:
                desktop.locator("#tone-map-height").select_option("1080")
            q=query(quality.value);assert q["height"]=="1080" and q["tone_map"]=="true" and q["audio_stream"]=="2" and int(q["start_ms"])>=1000
            expect(desktop.locator("#playback-mode")).to_contain_text("1080p")
            until(desktop,lambda:desktop.locator("#video").evaluate("v=>v.readyState>=1||!!v.error"),"quality restart state")
            desktop.locator("#audio-stream").select_option("1")
            with desktop.expect_response(lambda r:request_is_tone(r,ids["PQ tagged source"])) as audio:
                desktop.locator("#tone-map-start").click()
            assert query(audio.value)["audio_stream"]=="1"
            capture(desktop,"desktop-hdr-active-1440");desktop.locator("#close-player").click()
            until(desktop,lambda:desktop.request.get(base+"/api/admin/diagnostics").json().get("encoder_active",0)==0,"progressive job drained")
            verify_output(desktop,ids["PQ tagged source"],"actual-pq")
            desktop_play("Unsupported primaries");expect(desktop.locator("#compatibility-notice")).to_contain_text("No verified HDR-to-SDR conversion");assert desktop.locator("#tone-map-panel").get_attribute("hidden") is not None
            desktop.locator("#close-player").click()
            desktop_play("SDR source");until(desktop,lambda:desktop.locator("#video").evaluate("v=>v.readyState>=1"),"SDR original metadata")
            assert desktop.locator("#tone-map-panel").get_attribute("hidden") is not None and "tone_map" not in (desktop.locator("#video").get_attribute("src") or "")
            desktop.locator("#close-player").click()
            mobile=browser.new_page(viewport={"width":390,"height":844},is_mobile=True,has_touch=True);mobile.on("pageerror",lambda e:errors.append(str(e)))
            login(mobile,"/client/");mobile.get_by_role("button",name="Library",exact=True).tap()
            mobile.get_by_role("button",name="Details HLG tagged source",exact=True).tap();mobile.locator("#detail-play").tap()
            expect(mobile.locator("#tone-map-panel")).to_be_visible();expect(mobile.locator("#compatibility-notice")).to_contain_text("Source reports HLG")
            assert mobile.locator("#tone-map-start").bounding_box()["height"]>=44;mobile.locator("#tone-map-start").scroll_into_view_if_needed();capture(mobile,"pwa-hdr-option-390")
            with mobile.expect_response(lambda r:request_is_tone(r,ids["HLG tagged source"])) as mob:
                mobile.locator("#tone-map-start").tap()
            assert query(mob.value)["tone_map"]=="true"
            expect(mobile.locator("#playback-mode")).to_contain_text("HDR to SDR · CPU")
            mobile_decoded=decoded_or_error(mobile,"#player-status");mobile.locator("#close-player").tap()
            until(desktop,lambda:desktop.request.get(base+"/api/admin/diagnostics").json().get("encoder_active",0)==0,"mobile progressive job drained")
            verify_output(mobile,ids["HLG tagged source"],"actual-hlg")
            assert not errors,errors;browser.close()
        print("PASS: explicit real desktop/PWA CPU HDR-to-SDR query, source-time/audio/resolution restarts preserve opt-in, unsupported source hidden, actual PQ/HLG BT.709 H.264 8-bit output decoded by FFmpeg; Chromium playback observed:",first_decoded,mobile_decoded)
    finally:
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait(timeout=10)
