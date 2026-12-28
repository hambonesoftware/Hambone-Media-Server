"""Actual server group index, ordered group members, per-user ACL and real audio/photo bytes."""
import json, os, pathlib, secrets, socket, subprocess, tempfile, time, urllib.error, urllib.parse, urllib.request
import pexpect

ROOT=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))

with tempfile.TemporaryDirectory(prefix="hms-groups-") as td:
    root=pathlib.Path(td); media=root/"media";media.mkdir();data=root/"data"
    def sidecar(path,**meta):path.with_suffix(".json").write_text(json.dumps(meta))
    fixture=media/"Series One (2020) S01E02.mp4"
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=160x90:rate=10","-t","1","-c:v","libx264",str(fixture)],check=True)
    sidecar(fixture,title="Second episode",rating="G",genre="Adventure, Mystery")
    hidden=media/"Series One (2020) S01E10.mp4"; hidden.write_bytes(fixture.read_bytes());sidecar(hidden,title="Tenth episode",rating="R",genre="Adventure")
    single=media/"Other Series (2021) S02E01.mp4";single.write_bytes(fixture.read_bytes());sidecar(single,title="Other episode",rating="G",genre="Mystery")
    first=media/"01 Track.flac"
    subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","sine=frequency=440:sample_rate=48000","-t","1","-c:a","flac",str(first)],check=True)
    sidecar(first,title="First track",artist="A. Musician",album="Shared title",rating="G",genre="Jazz")
    second=media/"02 Track.flac";second.write_bytes(first.read_bytes());sidecar(second,title="Second track",artist="B. Musician",album="Shared title",rating="G")
    for parent in ["First/Trip","Second/Trip"]:
        folder=media/parent;folder.mkdir(parents=True)
        image=folder/"Photo.png"
        subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","testsrc2=size=160x90:rate=1","-frames:v","1","-threads","1",str(image)],check=True)
        sidecar(image,title=parent.split("/")[0]+" photo",rating="G")
    # Same title/year candidate versions, never auto-deleted. One is restricted.
    for i,rating in enumerate(("G","R")):
        copy=media/f"Version {i}.mp4";copy.write_bytes(fixture.read_bytes());sidecar(copy,title="Possible duplicate",year=2025,rating=rating)
    pw=secrets.token_urlsafe(24);viewer_pw=secrets.token_urlsafe(24)
    child=pexpect.spawn(str(binary),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(pw);child.expect("Confirm password");child.sendline(pw);child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    with socket.socket() as s:s.bind(("127.0.0.1",0));port=s.getsockname()[1]
    base=f"http://127.0.0.1:{port}"
    process=subprocess.Popen([str(binary),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    def req(route,token=None,method="GET",data=None):
        headers={}
        if token:headers["Authorization"]="Bearer "+token
        if data is not None:headers["Content-Type"]="application/json"
        r=urllib.request.Request(base+route,method=method,headers=headers,data=json.dumps(data).encode() if data is not None else None)
        try:
            with urllib.request.urlopen(r,timeout=10) as x:return x.status,x.read()
        except urllib.error.HTTPError as e:return e.code,e.read()
    def checked(route,token=None,method="GET",data=None,status=200):
        code,raw=req(route,token,method,data);assert code==status,(route,code,status,raw[:300])
        return json.loads(raw) if raw.startswith((b"{",b"[")) else raw
    def groups(facet,token,**opts):return checked("/api/groups?"+urllib.parse.urlencode({"facet":facet,**opts}),token)
    def members(facet,key,token,**opts):return checked("/api/media?"+urllib.parse.urlencode({"facet":facet,"group":key,**opts}),token)
    try:
        for _ in range(100):
            try:
                if req("/api/health")[0]==200:break
            except OSError:time.sleep(.1)
        else:raise RuntimeError("server not ready")
        admin=checked("/api/auth/login",method="POST",data={"username":"admin","password":pw})["token"]
        checked("/api/admin/scan",admin,"POST")
        assert req("/api/groups?facet=series")[0]==401
        series=groups("series",admin,limit=1);assert series["total"]==2 and len(series["items"])==1
        assert len(groups("series",admin,limit=1,offset=1)["items"])==1
        one=groups("series",admin,q="Series One")["items"][0];assert one["count"]==2 and one["title"]=="Series One" and one["subtitle"]=="2020"
        assert len(one["key"])==64
        first_page=members("series",one["key"],admin,sort="episode",limit=1)
        assert first_page["total"]==2 and first_page["items"][0]["title"]=="Second episode"
        assert members("series",one["key"],admin,sort="episode",limit=1,offset=1)["items"][0]["title"]=="Tenth episode"
        assert groups("artist",admin)["total"]==2
        albums=groups("album",admin)["items"];assert len(albums)==2 and len({a["key"] for a in albums})==2
        assert {a["subtitle"] for a in albums}=={"A. Musician","B. Musician"}
        member=members("album",albums[0]["key"],admin)["items"][0]
        assert member["kind"]=="music"
        audio=checked(f"/api/media/{member['id']}/stream",admin);assert audio.startswith(b"fLaC")
        saved=root/"stream.flac";saved.write_bytes(audio)
        assert subprocess.check_output(["ffprobe","-v","error","-select_streams","a:0","-show_entries","stream=codec_name","-of","csv=p=0",str(saved)],text=True).strip()=="flac"
        photos=groups("photo_album",admin)["items"];assert len(photos)==2 and len({x["key"] for x in photos})==2 and {x["title"] for x in photos}=={"Trip"}
        for group in photos:
            member=members("photo_album",group["key"],admin)["items"][0]
            assert member["kind"]=="photo"
            original=checked(f"/api/media/{member['id']}/stream",admin)
            assert original.startswith(b"\x89PNG\r\n\x1a\n")
            assert checked(f"/api/media/{member['id']}/artwork",admin)==original
        genres=groups("genre",admin)["items"];assert {v["title"] for v in genres}=={"Adventure","Mystery","Jazz"}
        assert next(g["count"] for g in genres if g["title"]=="Adventure")==2
        duplicate=groups("duplicates",admin)["items"];assert len(duplicate)==1 and duplicate[0]["title"]=="Possible duplicate" and duplicate[0]["count"]==2
        assert members("duplicates",duplicate[0]["key"],admin)["total"]==2
        assert req("/api/groups?facet=invalid",admin)[0]==400
        assert req("/api/media?facet=series&group=invalid",admin)[0]==400
        assert members("artist",one["key"],admin)["total"]==0
        checked("/api/admin/users",admin,"POST",{"username":"viewer","password":viewer_pw,"admin":False},201)
        uid=next(u["id"] for u in checked("/api/admin/users",admin) if u["username"]=="viewer")
        checked(f"/api/admin/users/{uid}/access",admin,"PUT",{"restricted":True,"libraries":[1],"max_rating":0},204)
        viewer=checked("/api/auth/login",method="POST",data={"username":"viewer","password":viewer_pw})["token"]
        visible=groups("series",viewer,q="Series One")["items"][0]
        assert visible["key"]==one["key"] and visible["count"]==1
        allowed=members("series",one["key"],viewer,sort="episode")
        assert allowed["total"]==1 and allowed["items"][0]["title"]=="Second episode"
        assert visible["artwork_id"]==allowed["items"][0]["id"]
        assert next(g["count"] for g in groups("genre",viewer)["items"] if g["title"]=="Adventure")==1
        assert groups("duplicates",viewer)["total"]==0
        assert members("duplicates",duplicate[0]["key"],viewer)["total"]==1
        checked(f"/api/admin/users/{uid}/access",admin,"PUT",{"restricted":True,"libraries":[],"max_rating":0},204)
        assert groups("series",viewer)["total"]==0 and members("series",one["key"],viewer)["total"]==0
        print("PASS: authenticated group pagination, chronological episodes, artist/album isolation, duplicate folder labels separated, genre and possible duplicate facets, actual audio and photo streams, rating and library ACL revalidation")
    finally:
        process.terminate()
        try:process.wait(timeout=10)
        except subprocess.TimeoutExpired:process.kill();process.wait()
