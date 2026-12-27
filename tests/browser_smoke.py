"""Optional Linux browser test: uses only generated media and ephemeral credentials.
Requires ffmpeg, chromium, pexpect and playwright (Python packages) installed.
Run after cargo build --locked, with optional HAMBONE_BIN and CHROMIUM_BIN.
"""
import os
import pathlib
import secrets
import socket
import subprocess
import tempfile
import time
import urllib.request
import pexpect
from playwright.sync_api import sync_playwright

ROOT = pathlib.Path(__file__).resolve().parents[1]
binary = pathlib.Path(os.environ.get("HAMBONE_BIN", ROOT / "target/debug/hambone-media-server"))
browser_path = os.environ.get("CHROMIUM_BIN")

with tempfile.TemporaryDirectory(prefix="hambone-smoke-") as td:
    root = pathlib.Path(td)
    media = root / "media"
    media.mkdir()
    data = root / "data"
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
                    "testsrc2=size=320x180:rate=24", "-t", "6", "-c:v",
                    "libvpx", "-pix_fmt", "yuv420p", str(media / "Synthetic sample.webm")],
                   check=True)
    password = secrets.token_urlsafe(20)
    child = pexpect.spawn(str(binary), ["--data-dir", str(data), "create-user",
                                      "--username", "admin", "--admin"],
                         encoding="utf-8", timeout=30)
    child.expect("Local password")
    child.sendline(password)
    child.expect("Confirm password")
    child.sendline(password)
    child.expect("Local user created")
    child.expect(pexpect.EOF)
    child.close()
    assert child.exitstatus == 0
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    url = f"http://127.0.0.1:{port}"
    server = subprocess.Popen([str(binary), "--data-dir", str(data), "serve",
                               "--media-root", str(media), "--port", str(port)],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(80):
            try:
                with urllib.request.urlopen(url + "/api/health", timeout=1) as resp:
                    assert resp.status == 200
                break
            except OSError:
                time.sleep(.15)
        else:
            raise RuntimeError("server did not start")
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(executable_path=browser_path, headless=True,
                                                   args=["--no-sandbox"])
            page = browser.new_page(viewport={"width": 1200, "height": 800})
            page.goto(url)
            page.locator("#username").fill("admin")
            page.locator("#password").fill("incorrect")
            page.get_by_role("button", name="Sign in").click()
            page.get_by_text("Invalid credentials or session").wait_for()
            page.locator("#password").fill(password)
            page.get_by_role("button", name="Sign in").click()
            page.get_by_text("Your library").wait_for()
            page.get_by_role("button", name="Scan library").click()
            page.get_by_role("heading", name="Synthetic sample").wait_for()
            page.get_by_role("button", name="♡ Favorite", exact=True).click()
            page.get_by_role("button", name="♥ Favorite", exact=True).wait_for()
            page.locator("#view").select_option("favorites")
            page.get_by_role("heading", name="Synthetic sample").wait_for()
            page.get_by_role("button", name="Play", exact=True).click()
            page.wait_for_function("document.querySelector('video').readyState >= 2")
            page.evaluate("document.querySelector('video').play()")
            page.wait_for_function("document.querySelector('video').currentTime > 0.4")
            page.evaluate("document.querySelector('video').currentTime=2.0")
            page.wait_for_function("document.querySelector('video').currentTime >= 2.0")
            page.evaluate("document.querySelector('video').pause()")
            page.wait_for_function("""async () => {
              const v = await fetch('/api/media/1/progress');
              return (await v.json()).position_ms >= 1000;
            }""")
            page.get_by_role("button", name="Sign out").click()
            page.get_by_role("heading", name="Welcome back.").wait_for()
            assert page.evaluate("fetch('/api/media').then(r=>r.status)") == 401
            browser.close()
        print("PASS: actual loopback HTTP server, local login, scan, browser playback, seek, progress and logout")
    finally:
        server.terminate()
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait(timeout=10)
