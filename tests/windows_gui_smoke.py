"""Actual Windows HWND first-run GUI smoke, only in a disposable runner profile.
No user media, credentials, network settings or real machine account changes.
"""
from contextlib import closing
import ctypes as C
from ctypes import wintypes as W
import http.cookiejar
import json
import os
import pathlib
import secrets
import socket
import subprocess
import tempfile
import time
import urllib.request
import urllib.error
import sys
import sqlite3

if sys.platform != "win32":
    print("SKIP: Windows notification-area UI requires Windows")
    sys.exit(0)

u=C.WinDLL("user32",use_last_error=True)
LPARAM=C.c_ssize_t
WPARAM=C.c_size_t
LRESULT=C.c_ssize_t
u.FindWindowW.argtypes=[W.LPCWSTR,W.LPCWSTR];u.FindWindowW.restype=W.HWND
u.IsWindowVisible.argtypes=[W.HWND];u.IsWindowVisible.restype=W.BOOL
u.GetDlgItem.argtypes=[W.HWND,C.c_int];u.GetDlgItem.restype=W.HWND
u.GetWindowThreadProcessId.argtypes=[W.HWND,C.POINTER(W.DWORD)];u.GetWindowThreadProcessId.restype=W.DWORD
u.SendMessageTimeoutW.argtypes=[W.HWND,W.UINT,WPARAM,LPARAM,W.UINT,W.UINT,C.POINTER(C.c_size_t)];u.SendMessageTimeoutW.restype=LRESULT
u.PostMessageW.argtypes=[W.HWND,W.UINT,WPARAM,LPARAM];u.PostMessageW.restype=W.BOOL
u.GetWindowLongW.argtypes=[W.HWND,C.c_int];u.GetWindowLongW.restype=C.c_long
ENUM=C.WINFUNCTYPE(W.BOOL,W.HWND,LPARAM)
u.EnumWindows.argtypes=[ENUM,LPARAM];u.EnumWindows.restype=W.BOOL
u.GetClassNameW.argtypes=[W.HWND,W.LPWSTR,C.c_int];u.GetClassNameW.restype=C.c_int
u.EnumChildWindows.argtypes=[W.HWND,ENUM,LPARAM];u.EnumChildWindows.restype=W.BOOL
u.GetDlgCtrlID.argtypes=[W.HWND];u.GetDlgCtrlID.restype=C.c_int
u.GetParent.argtypes=[W.HWND];u.GetParent.restype=W.HWND
u.GetWindowRect.argtypes=[W.HWND,C.POINTER(W.RECT)];u.GetWindowRect.restype=W.BOOL
u.GetClientRect.argtypes=[W.HWND,C.POINTER(W.RECT)];u.GetClientRect.restype=W.BOOL
u.ClientToScreen.argtypes=[W.HWND,C.POINTER(W.POINT)];u.ClientToScreen.restype=W.BOOL

# Hosted Windows service runners may have no interactive Explorer desktop.
# This is reported as a skip, never counted as visual tray acceptance.
if not u.FindWindowW("Shell_TrayWnd",None):
    print("SKIP: Windows runner has no Explorer notification area; GUI runtime unverified")
    sys.exit(0)

ROOT=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HMS_BIN",ROOT/"target/release/HMS.exe"))
WM_SETTEXT=0x000C
WM_GETTEXT=0x000D
WM_COMMAND=0x0111
WM_CLOSE=0x0010
GWL_STYLE=-16
ES_PASSWORD=0x0020
SMTO_ABORTIFHUNG=0x0002

def window(pid, cls, accept=lambda hwnd:True):
    matches=[]
    @ENUM
    def collect(hwnd,_):
        owner=W.DWORD()
        u.GetWindowThreadProcessId(hwnd,C.byref(owner))
        if owner.value==pid:
            name=C.create_unicode_buffer(256)
            u.GetClassNameW(hwnd,name,len(name))
            if name.value==cls and accept(hwnd):matches.append(hwnd)
        return True
    u.EnumWindows(collect,0)
    return matches[0] if matches else None

def read_control_text(hwnd,ident):
    field=u.GetDlgItem(hwnd,ident)
    if not field:return ""
    contents=C.create_unicode_buffer(2048);result=C.c_size_t()
    if not u.SendMessageTimeoutW(field,WM_GETTEXT,len(contents),C.addressof(contents),SMTO_ABORTIFHUNG,3000,C.byref(result)):return ""
    return contents.value

def set_control_text(field,text):
    assert field, "Missing native text control"
    contents=C.create_unicode_buffer(text)
    result=C.c_size_t()
    assert u.SendMessageTimeoutW(field,WM_SETTEXT,0,C.addressof(contents),SMTO_ABORTIFHUNG,3000,C.byref(result))
    return field

def set_text(dialog,ident,text):
    return set_control_text(u.GetDlgItem(dialog,ident),text)

def file_dialog_path(hwnd,path):
    # Standard Explorer-style file dialog Edit (edt1 / nested cmb13).
    candidates=[]
    @ENUM
    def child(field,_):
        klass=C.create_unicode_buffer(80);u.GetClassNameW(field,klass,len(klass))
        if klass.value=="Edit" and u.IsWindowVisible(field):
            parent=u.GetParent(field)
            ident=u.GetDlgCtrlID(field)
            parent_id=u.GetDlgCtrlID(parent) if parent else 0
            candidates.append((0 if ident in (1152,1148) or parent_id in (1148,1152) else 1,field))
        return True
    u.EnumChildWindows(hwnd,child,0)
    assert candidates,"No native filename edit in file picker"
    candidates.sort(key=lambda row:row[0])
    set_control_text(candidates[0][1],str(path))
    click(hwnd,1)

def native_capture(hwnd,name):
    if not os.environ.get("HMS_WINDOWS_VISUAL_DIR"):return
    from PIL import ImageGrab
    rect=W.RECT();assert u.GetClientRect(hwnd,C.byref(rect))
    point=W.POINT(0,0);assert u.ClientToScreen(hwnd,C.byref(point))
    # Client-area capture avoids unrelated desktop content at window borders.
    out=pathlib.Path(os.environ["HMS_WINDOWS_VISUAL_DIR"]);out.mkdir(parents=True,exist_ok=True)
    shot=ImageGrab.grab(bbox=(point.x,point.y,point.x+rect.right,point.y+rect.bottom))
    assert shot.width>=400 and shot.height>=240
    shot.save(out/(name+".png"))

def describe_windows(pid):
    """Every visible window of the process with its text, to explain a failure."""
    lines=[]
    def label(hwnd):
        name=C.create_unicode_buffer(80);u.GetClassNameW(hwnd,name,len(name))
        value=C.create_unicode_buffer(400);result=C.c_size_t();u.SendMessageTimeoutW(hwnd,0x000D,len(value),C.addressof(value),SMTO_ABORTIFHUNG,1000,C.byref(result))
        return f"{name.value} id={u.GetDlgCtrlID(hwnd)} enabled={bool(u.IsWindowEnabled(hwnd))} {value.value!r}"
    @ENUM
    def child(hwnd,_):
        if u.IsWindowVisible(hwnd):lines.append("    "+label(hwnd))
        return True
    @ENUM
    def top(hwnd,_):
        owner=W.DWORD();u.GetWindowThreadProcessId(hwnd,C.byref(owner))
        if owner.value==pid and u.IsWindowVisible(hwnd):
            lines.append(f"  {hwnd} "+label(hwnd));u.EnumChildWindows(hwnd,child,0)
        return True
    u.EnumWindows(top,0)
    return "\n".join(lines) or "  (none)"

def click(dialog, ident):
    child=u.GetDlgItem(dialog,ident)
    assert child, f"Missing native button {ident}"
    # WM_COMMAND/BN_CLICKED is the exact handler used by a native button click.
    assert u.PostMessageW(dialog,WM_COMMAND,ident,child)

with tempfile.TemporaryDirectory(prefix="hambone-ui-") as td:
    root=pathlib.Path(td);media=root/"media";media.mkdir();appdata=root/"localapp";appdata.mkdir()
    data=appdata/"HamboneMediaServer"
    password=secrets.token_urlsafe(24)
    # Occupy the normal default safely to prove automatic coexistence.
    occupied=socket.socket()
    try:
        occupied.bind(("127.0.0.1",8096));occupied.listen()
        own_listener=True
    except OSError:
        occupied.close();own_listener=False
    env={**os.environ,"LOCALAPPDATA":str(appdata),"HAMBONE_NO_BROWSER":"1"}
    proc=subprocess.Popen([str(binary)],env=env)
    def wait_for(fn,desc,seconds=40):
        deadline=time.monotonic()+seconds
        while time.monotonic()<deadline:
            if proc.poll() is not None:raise RuntimeError(f"HMS exited before {desc}, code {proc.returncode}")
            try:
                value=fn()
                if value:return value
            except OSError:pass
            time.sleep(.15)
        raise AssertionError(desc)
    try:
        dlg=wait_for(lambda: (lambda h:h if h and u.IsWindowVisible(h) and u.GetDlgItem(h,10) else None)(window(proc.pid,"HamboneSetupWindow")),"visible first-run settings window")
        native_capture(dlg,"native-first-run")
        # Browse really opens a Windows shell folder chooser, not a CLI prompt.
        click(dlg,11)
        chooser=wait_for(lambda:(lambda h:h if h and u.IsWindowVisible(h) else None)(window(proc.pid,"#32770")),"native folder browser")
        assert u.PostMessageW(chooser,WM_CLOSE,0,0)
        wait_for(lambda:window(proc.pid,"#32770") is None,"folder picker closed")
        set_text(dlg,10,str(media))
        # Keep safe defaults: admin, automatic scan, default local port and no LAN.
        # Do not fill the advanced username/port/scan/encoder controls.
        assert u.IsWindowVisible(u.GetDlgItem(dlg,27)), "Advanced toggle missing"
        assert u.IsWindowVisible(u.GetDlgItem(dlg,28)), "Defaults summary missing"
        for ident in (12,15,17,19,20,21):
            assert not u.IsWindowVisible(u.GetDlgItem(dlg,ident)), ("Advanced control not collapsed",ident)
        click(dlg,27)
        wait_for(lambda:u.IsWindowVisible(u.GetDlgItem(dlg,12)) and u.IsWindowVisible(u.GetDlgItem(dlg,15)),"advanced controls expanded")
        native_capture(dlg,"native-advanced-settings")
        click(dlg,27)
        wait_for(lambda:not u.IsWindowVisible(u.GetDlgItem(dlg,12)),"advanced controls collapsed")
        # A mistake is explained, and nothing already typed is lost.
        set_text(dlg,10,str(root/"missing"));p1=set_text(dlg,13,password);p2=set_text(dlg,14,password)
        click(dlg,25)
        problem=wait_for(lambda:(lambda h:h if h and u.IsWindowVisible(h) else None)(window(proc.pid,"#32770")),"missing folder explained")
        assert u.PostMessageW(problem,WM_CLOSE,0,0)
        wait_for(lambda:window(proc.pid,"#32770") is None,"missing folder message closed")
        assert u.IsWindowVisible(dlg) and not (data/"launcher.json").exists()
        set_text(dlg,10,str(media))
        assert u.GetWindowLongW(p1,GWL_STYLE)&ES_PASSWORD
        assert u.GetWindowLongW(p2,GWL_STYLE)&ES_PASSWORD
        click(dlg,25)
        cfg=data/"launcher.json"
        wait_for(lambda:cfg.is_file(),"GUI saved launcher configuration")
        raw=cfg.read_bytes();settings=json.loads(raw)
        assert settings["bind"]=="127.0.0.1" and settings["scanInterval"]==15
        assert password.encode() not in raw
        port=settings["port"]
        # Wait until collision-safe alternate has been persisted, if needed.
        if own_listener:
            def alternate():
                saved=json.loads(cfg.read_bytes())
                return saved["port"] if saved["port"]!=8096 else None
            port=wait_for(alternate,"automatically persisted free port")
        assert 1<=port<=65535
        origin=f"http://127.0.0.1:{port}"
        def healthy():
            with urllib.request.urlopen(origin+"/api/health",timeout=1) as r:
                payload=json.load(r)
                assert payload["name"]=="Hambone Media Server"
                assert len(payload["tray_instance"])==32
                return True
        wait_for(healthy,"GUI-started owned child HTTP readiness")
        jar=http.cookiejar.CookieJar()
        auth=urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar))
        req=urllib.request.Request(origin+"/api/auth/login",data=json.dumps({"username":"admin","password":password}).encode(),
                                   headers={"Origin":origin,"Content-Type":"application/json"},method="POST")
        with auth.open(req,timeout=10) as r:assert r.status==200
        # Setup alone starts the first scan; nobody has to find a scan button.
        def scanned():
            with auth.open(origin+"/api/admin/scan/status",timeout=10) as r:return json.load(r)["last_finished"] is not None
        wait_for(scanned,"automatic first scan")
        with auth.open(origin+"/client/",timeout=10) as r:assert r.status==200 and b"Hambone Media" in r.read()
        # The visible service is precisely the same executable. No external server
        # file was staged into this disposable data directory.
        assert not (data/"hambone-media-server.exe").exists()
        tray=wait_for(lambda:window(proc.pid,"HamboneMediaTrayWindow"),"notification controller")
        # This message is the same native command handler the tray menu uses.
        def command(ident):assert u.PostMessageW(tray,WM_COMMAND,ident,0)
        def modal(desc,ident=None):
            return wait_for(lambda:window(proc.pid,"#32770",lambda h:u.IsWindowVisible(h) and (ident is None or bool(u.GetDlgItem(h,ident)))),desc)
        def modal_closed():
            wait_for(lambda:window(proc.pid,"#32770") is None,"native dialog closed")
        def stopped():
            try: urllib.request.urlopen(origin+"/api/health",timeout=.3)
            except OSError: return True
            return False
        def request(path,method="GET",payload=None,client=auth):
            body=json.dumps(payload).encode() if payload is not None else None
            headers={"Origin":origin,"Content-Type":"application/json"}
            r=urllib.request.Request(origin+path,data=body,headers=headers,method=method)
            try:
                with client.open(r,timeout=10) as x:return x.status,x.read()
            except urllib.error.HTTPError as e:return e.code,e.read()

        # Confirm and toggle the optional per-user sign-in startup entry only in
        # the disposable Windows Actions profile, never on a developer's live PC.
        if os.environ.get("GITHUB_ACTIONS")=="true" or os.environ.get("HMS_TEST_DISPOSABLE_PROFILE")=="1":
            import winreg
            runkey=r"Software\Microsoft\Windows\CurrentVersion\Run"
            runname="HamboneMediaServer"
            def startup_value():
                with winreg.OpenKey(winreg.HKEY_CURRENT_USER,runkey) as k:
                    try:return winreg.QueryValueEx(k,runname)[0]
                    except FileNotFoundError:return None
            assert startup_value() is None,"disposable profile already has HMS start-up value"
            try:
                command(110);click(modal("startup confirmation",6),6);modal_closed()
                expected=wait_for(startup_value,"startup value written")
                assert expected.startswith('"') and expected.endswith('"')
                assert pathlib.Path(expected[1:-1]).resolve()==binary.resolve()
                command(110);click(modal("disable startup confirmation",6),6);modal_closed()
                wait_for(lambda:startup_value() is None,"startup value removed")
            finally:
                if startup_value() is not None:
                    with winreg.OpenKey(winreg.HKEY_CURRENT_USER,runkey,0,winreg.KEY_SET_VALUE) as k:
                        winreg.DeleteValue(k,runname)
        else:
            print("SKIP: actual startup registry toggle requires a disposable Windows profile")

        # Add another folder while the server runs: it restarts and scans by itself.
        extra=root/"More films";extra.mkdir();(extra/"Second Film.mp4").write_bytes(b"\0"*64)
        command(107);picker=modal("folder dialog while running",1)
        # Windows opens a typed folder first, then Select Folder chooses it; Wine chooses it at once.
        time.sleep(2);file_dialog_path(picker,extra)
        find_confirm=lambda:window(proc.pid,"#32770",lambda h:h!=picker and u.IsWindowVisible(h) and bool(u.GetDlgItem(h,2)))
        try:
            try:confirm=wait_for(find_confirm,"folder chosen",5)
            except AssertionError:
                click(picker,1);confirm=wait_for(find_confirm,"add folder confirmation")
        except AssertionError:
            print("Folder dialog",picker,"- open windows:\n"+describe_windows(proc.pid),flush=True);raise
        click(confirm,1)
        def added():
            code,body=request("/api/libraries")
            return code==200 and "More films" in [x["name"] for x in json.loads(body)]
        wait_for(added,"folder added and server restarted")
        wait_for(lambda:json.loads(request("/api/media")[1])["total"]==1,"added folder scanned")

        # Backup from the actual stopped tray, then change the active catalogue
        # through the actual server before restoring the prior snapshot.
        command(102);wait_for(stopped,"native Stop released listening port");time.sleep(1)
        command(111)
        movie_folder=modal("typed Movies library native folder picker")
        assert u.PostMessageW(movie_folder,WM_CLOSE,0,0)
        modal_closed()
        snapshot=root/"tray-backup.sqlite3"
        command(108)
        backup_dlg=wait_for(lambda:window(proc.pid,"HamboneDatabaseWindow"),"native backup dialog")
        native_capture(backup_dlg,"native-backup")
        click(backup_dlg,202);chooser=modal("native backup save picker")
        assert u.PostMessageW(chooser,WM_CLOSE,0,0);modal_closed()
        set_text(backup_dlg,201,str(snapshot));click(backup_dlg,203)
        wait_for(snapshot.is_file,"native backup file created")
        wait_for(lambda:"Backup saved." in read_control_text(backup_dlg,205),"real backup success status")
        native_capture(backup_dlg,"native-backup-success")
        click(backup_dlg,203)
        wait_for(lambda:window(proc.pid,"HamboneDatabaseWindow") is None,"backup window closed")
        command(101);wait_for(healthy,"tray restart")
        assert request("/api/admin/users","POST",{"username":"after_backup","password":secrets.token_urlsafe(24),"admin":False})[0]==201
        command(102);wait_for(stopped,"server stopped before restore");time.sleep(1)
        command(109)
        restore_dlg=wait_for(lambda:window(proc.pid,"HamboneDatabaseWindow"),"native restore dialog")
        native_capture(restore_dlg,"native-restore")
        click(restore_dlg,202);chooser=modal("native restore open picker")
        assert u.PostMessageW(chooser,WM_CLOSE,0,0);modal_closed()
        set_text(restore_dlg,201,str(snapshot));click(restore_dlg,203)
        confirm=modal("restore Yes/No confirmation",6)
        click(confirm,6)
        recovery=wait_for(lambda:next(iter(data.glob("recovery-before-restore-*/hambone.sqlite3")),None),"retained previous database")
        wait_for(lambda:"Database restored." in read_control_text(restore_dlg,205),"real restore success status")
        assert pathlib.Path(read_control_text(restore_dlg,201)).resolve()==recovery.resolve()
        native_capture(restore_dlg,"native-restore-success")
        click(restore_dlg,203)
        wait_for(lambda:window(proc.pid,"HamboneDatabaseWindow") is None,"restore window closed")
        with closing(sqlite3.connect(recovery)) as c:
            assert c.execute("SELECT count(*) FROM users WHERE username='after_backup'").fetchone()==(1,)
        with closing(sqlite3.connect(data/"hambone.sqlite3")) as c:
            assert c.execute("SELECT count(*) FROM users WHERE username='after_backup'").fetchone()==(0,)
        assert json.loads(cfg.read_bytes())["port"]==port
        command(101);wait_for(healthy,"tray restarted restored database")
        assert request("/api/auth/me")[0]==401,"restored old session survived"
        assert request("/api/auth/login","POST",{"username":"admin","password":password})[0]==200
        assert u.PostMessageW(tray,WM_CLOSE,0,0)
        assert proc.wait(timeout=25)==0
        try:urllib.request.urlopen(origin+"/api/health",timeout=1)
        except OSError:pass
        else:raise AssertionError("GUI exit left the engine listening")
        if own_listener:
            with socket.create_connection(("127.0.0.1",8096),timeout=1):pass
        print("PASS: Windows folder picker, default admin/password-only setup and auto-scan, collision-safe HMS child local login/PWA and graceful tray stop/restart/exit, native backup and restore, recovery snapshot and optional startup toggle")
    finally:
        if proc.poll() is None:
            proc.terminate();proc.wait(timeout=10)
        if own_listener:occupied.close()
