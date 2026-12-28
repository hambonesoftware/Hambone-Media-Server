"""Actual Windows HWND first-run GUI smoke, only in a disposable runner profile.
No user media, credentials, network settings or real machine account changes.
"""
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
import sys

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

# Hosted Windows service runners may have no interactive Explorer desktop.
# This is reported as a skip, never counted as visual tray acceptance.
if not u.FindWindowW("Shell_TrayWnd",None):
    print("SKIP: Windows runner has no Explorer notification area; GUI runtime unverified")
    sys.exit(0)

ROOT=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HMS_BIN",ROOT/"target/release/HMS.exe"))
WM_SETTEXT=0x000C
WM_COMMAND=0x0111
WM_CLOSE=0x0010
GWL_STYLE=-16
ES_PASSWORD=0x0020
SMTO_ABORTIFHUNG=0x0002

def window(pid, cls):
    matches=[]
    @ENUM
    def collect(hwnd,_):
        owner=W.DWORD()
        u.GetWindowThreadProcessId(hwnd,C.byref(owner))
        if owner.value==pid:
            name=C.create_unicode_buffer(256)
            u.GetClassNameW(hwnd,name,len(name))
            if name.value==cls:matches.append(hwnd)
        return True
    u.EnumWindows(collect,0)
    return matches[0] if matches else None

def set_text(dialog, ident, text):
    field=u.GetDlgItem(dialog,ident)
    assert field, f"Missing native edit control {ident}"
    contents=C.create_unicode_buffer(text)
    result=C.c_size_t()
    assert u.SendMessageTimeoutW(field,WM_SETTEXT,0,C.addressof(contents),SMTO_ABORTIFHUNG,3000,C.byref(result))
    return field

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
    env={**os.environ,"LOCALAPPDATA":str(appdata)}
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
        click(dlg,27)
        wait_for(lambda:not u.IsWindowVisible(u.GetDlgItem(dlg,12)),"advanced controls collapsed")
        p1=set_text(dlg,13,password);p2=set_text(dlg,14,password)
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
        with auth.open(origin+"/client/",timeout=10) as r:assert r.status==200 and b"Hambone Media" in r.read()
        # The visible service is precisely the same executable. No external server
        # file was staged into this disposable data directory.
        assert not (data/"hambone-media-server.exe").exists()
        tray=wait_for(lambda:window(proc.pid,"HamboneMediaTrayWindow"),"notification controller")
        assert u.PostMessageW(tray,WM_CLOSE,0,0)
        assert proc.wait(timeout=25)==0
        try:urllib.request.urlopen(origin+"/api/health",timeout=1)
        except OSError:pass
        else:raise AssertionError("GUI exit left the engine listening")
        if own_listener:
            with socket.create_connection(("127.0.0.1",8096),timeout=1):pass
        print("PASS: Windows folder picker, default admin/password-only setup and auto-scan, collision-safe HMS child local login/PWA and graceful tray exit")
    finally:
        if proc.poll() is None:
            proc.terminate();proc.wait(timeout=10)
        if own_listener:occupied.close()
