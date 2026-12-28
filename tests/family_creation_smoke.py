"""Atomic restricted-family account creation through the real Rust HTTP server."""
import concurrent.futures
import json
import os
import pathlib
import secrets
import socket
import sqlite3
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
import pexpect

ROOT=pathlib.Path(__file__).resolve().parents[1]
BIN=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))
with tempfile.TemporaryDirectory(prefix="hambone-family-create-") as tmp:
    root=pathlib.Path(tmp);media=root/"media";media.mkdir();data=root/"data"
    for title,rating in [("Family G","G"),("Teens","PG-13"),("Unreviewed",None)]:
        (media/f"{title}.mp4").write_bytes(b"synthetic ACL fixture only")
        if rating:(media/f"{title}.json").write_text(json.dumps({"rating":rating}))
    admin_pw=secrets.token_urlsafe(20)
    child=pexpect.spawn(str(BIN),["--data-dir",str(data),"create-user","--username","admin","--admin"],encoding="utf-8",timeout=30)
    child.expect("Local password");child.sendline(admin_pw)
    child.expect("Confirm password");child.sendline(admin_pw)
    child.expect("Local user created");child.expect(pexpect.EOF);child.close()
    assert child.exitstatus==0
    with socket.socket() as s:
        s.bind(("127.0.0.1",0));port=s.getsockname()[1]
    origin=f"http://127.0.0.1:{port}"
    server=subprocess.Popen([str(BIN),"--data-dir",str(data),"serve","--media-root",str(media),"--port",str(port)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    def req(path,method="GET",token=None,payload=None):
        headers={"Origin":origin}
        if token:headers["Authorization"]="Bearer "+token
        body=None
        if payload is not None:
            body=json.dumps(payload).encode();headers["Content-Type"]="application/json"
        try:
            with urllib.request.urlopen(urllib.request.Request(origin+path,data=body,headers=headers,method=method),timeout=30) as r:return r.status,r.read()
        except urllib.error.HTTPError as e:return e.code,e.read()
    def j(path,token):
        status,body=req(path,token=token)
        assert status==200,(path,status,body)
        return json.loads(body)
    def login(name,pw):
        status,body=req("/api/auth/login","POST",payload={"username":name,"password":pw})
        if status!=200:return status,None
        return status,json.loads(body)["token"]
    def token(name,pw):
        status,value=login(name,pw);assert status==200,(name,status)
        return value
    def create(name,pw,admin,**scope):
        return {"username":name,"password":pw,"admin":admin,**scope}
    def assert_empty(viewer,ids):
        assert j("/api/media",viewer)["total"]==0
        for mid in ids.values():
            base=f"/api/media/{mid}"
            for suffix in ("","/stream","/probe","/artwork","/progress","/subtitles"):
                assert req(base+suffix,token=viewer)[0]==404,(mid,suffix)
    try:
        for _ in range(150):
            try:
                if req("/api/health")[0]==200:break
            except OSError:time.sleep(.1)
        else:raise RuntimeError("server not started")
        admin=token("admin",admin_pw)
        assert req("/api/admin/scan","POST",admin)[0]==200
        ids={x["title"]:x["id"] for x in j("/api/media",admin)["items"]}
        assert set(ids)=={"Family G","Teens","Unreviewed"}

        # Simultaneous login attempt while the account is being hashed/created. Either the
        # account does not exist yet (401), or its very first valid session has no grants.
        child_pw=secrets.token_urlsafe(20)
        child_payload=create("restricted_new",child_pw,False,restricted=True,libraries=[],max_rating=0)
        with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
            created=pool.submit(req,"/api/admin/users","POST",admin,child_payload)
            early_status,viewer=login("restricted_new",child_pw)
            assert early_status in (200,401),early_status
            if early_status==200:assert_empty(viewer,ids)
            status,body=created.result();assert status==201,(status,body)
        if not viewer:viewer=token("restricted_new",child_pw)
        assert_empty(viewer,ids)
        users={x["username"]:x for x in j("/api/admin/users",admin)}
        first=users["restricted_new"]
        assert first["restricted"] is True and first["libraries"]==[] and first["max_rating"]==0
        assert j("/api/downloads/capabilities",viewer)["eligible"] is False

        # Explicit atomic grant and minimum rating: unknown and above-tier denied immediately.
        scoped_pw=secrets.token_urlsafe(20)
        assert req("/api/admin/users","POST",admin,create("scoped_new",scoped_pw,False,restricted=True,libraries=[1,1],max_rating=0))[0]==201
        scoped=token("scoped_new",scoped_pw)
        assert {x["title"] for x in j("/api/media",scoped)["items"]}=={"Family G"}
        assert req(f"/api/media/{ids['Family G']}/stream",token=scoped)[0]==200
        for name in ("Teens","Unreviewed"):
            assert req(f"/api/media/{ids[name]}/stream",token=scoped)[0]==404
        scoped_account=next(x for x in j("/api/admin/users",admin) if x["username"]=="scoped_new")
        assert scoped_account["restricted"] is True and scoped_account["libraries"]==[1]

        # Omitted scope fields preserve legacy unrestricted behavior; explicit unrestricted
        # stays available without grants/rating restrictions.
        legacy_pw=secrets.token_urlsafe(20)
        assert req("/api/admin/users","POST",admin,create("legacy_new",legacy_pw,False))[0]==201
        legacy=token("legacy_new",legacy_pw)
        assert {x["title"] for x in j("/api/media",legacy)["items"]}==set(ids)
        assert req("/api/admin/users","POST",admin,create("explicit_adult",secrets.token_urlsafe(20),False,restricted=False,libraries=[],max_rating=0))[0]==201
        # Optional restricted:true with omitted remaining scope defaults to no grants / tier0.
        assert req("/api/admin/users","POST",admin,create("restricted_defaults",secrets.token_urlsafe(20),False,restricted=True))[0]==201

        invalid=[
            ("unknown_library",False,{"restricted":True,"libraries":[1,99999],"max_rating":0},400),
            ("invalid_rating",False,{"restricted":True,"libraries":[1],"max_rating":5},400),
            ("negative_rating",False,{"restricted":True,"max_rating":-1},400),
            ("restricted_admin",True,{"restricted":True,"libraries":[1]},400),
            ("ambiguous_scope",False,{"libraries":[],"max_rating":0},400),
            ("unrestricted_grants",False,{"restricted":False,"libraries":[1]},400),
            ("unrestricted_rating",False,{"restricted":False,"max_rating":1},400),
            ("null_scope",False,{"restricted":None},422),
            ("too_many_grants",False,{"restricted":True,"libraries":[1]*251},400),
        ]
        for name,is_admin,scope,expected in invalid:
            code,body=req("/api/admin/users","POST",admin,create(name,secrets.token_urlsafe(20),is_admin,**scope))
            assert code==expected,(name,code,expected,body)
        # A conflicting username must not modify the existing account's original policy.
        assert req("/api/admin/users","POST",admin,create("restricted_new",secrets.token_urlsafe(20),False))[0]==409
        assert req("/api/admin/users","POST",viewer,create("forbidden_new",secrets.token_urlsafe(20),False))[0]==403
        users={x["username"]:x for x in j("/api/admin/users",admin)}
        assert set(users)=={"admin","restricted_new","scoped_new","legacy_new","explicit_adult","restricted_defaults"},users
        assert users["restricted_new"]["restricted"] is True and users["restricted_new"]["libraries"]==[]
        assert users["explicit_adult"]["restricted"] is False and users["legacy_new"]["restricted"] is False
        assert users["restricted_defaults"]["restricted"] is True and users["restricted_defaults"]["libraries"]==[]
        assert_empty(viewer,ids)
        # Examine the committed database through a second independent SQLite connection.
        databases=list(data.glob("*.sqlite*"))
        database=next((p for p in databases if p.suffix in (".sqlite",".sqlite3")),None)
        if database is None:database=next(p for p in data.glob("*.db"))
        con=sqlite3.connect(database)
        try:
            rows=con.execute("SELECT u.username,r.user_id IS NOT NULL,coalesce(l.max_rating,-1) FROM users u LEFT JOIN restrictions r ON r.user_id=u.id LEFT JOIN rating_limits l ON l.user_id=u.id ORDER BY u.username").fetchall()
            expected=[("admin",0,-1),("explicit_adult",0,-1),("legacy_new",0,-1),("restricted_defaults",1,0),("restricted_new",1,0),("scoped_new",1,0)]
            assert rows==expected,rows
            grants=con.execute("SELECT u.username,g.library_id FROM library_grants g JOIN users u ON u.id=g.user_id").fetchall()
            assert grants==[("scoped_new",1)],grants
        finally:con.close()
        print("PASS: concurrent first login never sees unrestricted catalog; zero grants and rated grant scopes committed atomically; duplicate/invalid/admin/null/ambiguous scope rejected without partial account; legacy and explicit adult behavior preserved")
    finally:
        server.terminate()
        try:server.wait(timeout=10)
        except subprocess.TimeoutExpired:server.kill();server.wait()
