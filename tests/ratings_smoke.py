"""Actual server socket: rating ACLs, rich metadata and policy changes."""
import json, os, pathlib, secrets, socket, subprocess, tempfile, time, urllib.error, urllib.request
import pexpect

root=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HAMBONE_BIN",root/"target/debug/hambone-media-server"))
with tempfile.TemporaryDirectory(prefix="hambone-ratings-") as td:
    td=pathlib.Path(td); media=td/"media";media.mkdir();data=td/"data"
    for name in ["Kids","Teen","Adult","Unknown","Unrecognized"]:
        (media/f"{name}.mp4").write_bytes(b"synthetic fixture")
    (media/"Kids.nfo").write_text("<movie><title>Kids</title><mpaa>G</mpaa><originaltitle>Original</originaltitle><tagline>Explore</tagline><studio>Fixture</studio><director>Person</director><actor><name>Actor</name></actor><runtime>100</runtime></movie>")
    for name,rating in [("Teen","PG-13"),("Adult","R"),("Unrecognized","NR")]:
        (media/f"{name}.json").write_text(json.dumps({"rating":rating}))
    (media/"Teen.en.srt").write_text("1\n00:00:01,000 --> 00:00:02,000\nfixture\n")
    password=secrets.token_urlsafe(20)
    child=pexpect.spawn(str(binary),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(password);child.expect("Confirm password");child.sendline(password);child.expect("Local user created");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    url=f"http://127.0.0.1:{port}"
    server=subprocess.Popen([str(binary),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    def req(path,method="GET",token=None,payload=None):
        headers={}
        if token: headers["Authorization"]="Bearer "+token
        body=None
        if payload is not None:body=json.dumps(payload).encode();headers["Content-Type"]="application/json"
        try:
            with urllib.request.urlopen(urllib.request.Request(url+path,data=body,headers=headers,method=method),timeout=10) as r:return r.status,r.read()
        except urllib.error.HTTPError as e:return e.code,e.read()
    def login(name,pwd):
        code,body=req("/api/auth/login","POST",payload={"username":name,"password":pwd})
        assert code==200,(code,body)
        return json.loads(body)["token"]
    try:
        for _ in range(100):
            try:
                if req("/api/health")[0]==200:break
            except OSError:time.sleep(.15)
        else:raise RuntimeError("server did not start")
        admin=login("admin",password)
        assert req("/api/admin/scan","POST",admin)[0]==200
        items=json.loads(req("/api/media",token=admin)[1])["items"]
        ids={i["title"]:i["id"] for i in items}
        kids=next(i for i in items if i["title"]=="Kids")
        assert kids["metadata"]["cast"]=="Actor" and kids["metadata"]["runtime_minutes"]==100
        viewer_pwd=secrets.token_urlsafe(20)
        assert req("/api/admin/users","POST",admin,{"username":"viewer","password":viewer_pwd,"admin":False})[0]==201
        viewer=login("viewer",viewer_pwd)
        uid=next(a["id"] for a in json.loads(req("/api/admin/users",token=admin)[1]) if a["username"]=="viewer")
        access=f"/api/admin/users/{uid}/access"
        def restrict(tier):
            assert req(access,"PUT",admin,{"restricted":True,"libraries":[1],"max_rating":tier})[0]==204
        def browse(query=""):
            return {i["title"] for i in json.loads(req("/api/media"+query,token=viewer)[1])["items"]}
        assert browse()==set(ids)
        restrict(2);assert browse()=={"Kids","Teen"}
        teen=ids["Teen"]; tpath=f"/api/media/{teen}"
        assert req(tpath+"/stream",token=viewer)[0]==200
        tracks=json.loads(req(tpath+"/subtitles",token=viewer)[1])
        assert req(tracks[0]["url"],token=viewer)[0]==200
        assert req(tpath+"/favorite","PUT",viewer,{"favorite":True})[0]==204
        assert req(tpath+"/progress","PUT",viewer,{"position_ms":1000,"duration_ms":2000,"completed":False})[0]==200
        assert req("/api/collections","POST",viewer,{"name":"Test","media_ids":[teen]})[0]==204
        restrict(0);assert browse()=={"Kids"};assert browse("?q=Teen")==set();assert browse("?view=favorites")==set();assert browse("?view=continue")==set()
        for name in ["Teen","Adult","Unknown","Unrecognized"]:
            path=f"/api/media/{ids[name]}"
            for suffix in ["","/stream","/transcode","/probe","/progress","/subtitles","/embedded-subtitles","/embedded-subtitles/0","/artwork"]:
                assert req(path+suffix,token=viewer)[0]==404,(name,suffix)
            assert req(path+"/hls","POST",viewer,{})[0]==404
        assert req(tracks[0]["url"],token=viewer)[0]==404
        assert json.loads(req("/api/collections",token=viewer)[1])[0]["media_ids"]==[]
        assert req("/api/collections","POST",viewer,{"name":"Denied","media_ids":[teen]})[0]==404
        restrict(4);assert browse()=={"Kids","Teen","Adult"}
        assert req(access,"PUT",viewer,{"restricted":False,"libraries":[]})[0]==403
        assert req(access,"PUT",admin,{"restricted":True,"libraries":[1],"max_rating":9})[0]==400
        assert req(f"/api/media/{ids['Kids']}/metadata","PUT",admin,{"title":"Kids","rating":"NR","director":"Manual"})[0]==204
        assert req("/api/admin/scan","POST",admin)[0]==200;assert browse()=={"Teen","Adult"}
        print("PASS: real HTTP rating tiers, fail-closed unknown ratings, sidecar/metadata precedence, media routes and post-restriction collections/progress/favorites")
    finally:
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait(timeout=10)
