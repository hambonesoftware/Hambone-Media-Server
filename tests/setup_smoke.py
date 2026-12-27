"""Interactive native first-run setup smoke, no PowerShell or real user media."""
import json, os, pathlib, secrets, subprocess, tempfile
import pexpect
ROOT=pathlib.Path(__file__).resolve().parents[1]
binary=pathlib.Path(os.environ.get("HAMBONE_BIN",ROOT/"target/debug/hambone-media-server"))
with tempfile.TemporaryDirectory(prefix="hambone-native-setup-") as td:
    root=pathlib.Path(td);media=root/"Media Library";media.mkdir();data=root/"private"
    password=secrets.token_urlsafe(22)
    args=["--data-dir",str(data),"setup"]
    child=pexpect.spawn(str(binary),args,encoding="utf-8",timeout=30)
    for prompt,answer in [("Primary media directory:",str(media)),("Optional trusted ffmpeg.exe",""),("Optional trusted ffprobe.exe",""),("Auto-scan interval","15"),("First administrator username",""),("Local password",password),("Confirm password",password)]:
        child.expect_exact(prompt);child.sendline(answer)
    child.expect("Hambone setup saved");child.expect(pexpect.EOF);child.close();assert child.exitstatus==0
    config=data/"launcher.json";before=config.read_bytes();settings=json.loads(before)
    assert pathlib.Path(settings["media"])==media.resolve()
    assert settings["ffmpeg"] is None and settings["ffprobe"] is None
    assert settings["encoder"]=="cpu" and settings["scanInterval"]==15
    assert password.encode() not in before
    subprocess.run([str(binary),"--data-dir",str(data),"check-admin"],check=True)
    rerun=subprocess.run([str(binary),*args],check=True,capture_output=True,text=True)
    assert "Existing local administrator retained" in rerun.stdout
    assert config.read_bytes()==before
    print("PASS: native setup creates admin and private launcher config; rerun preserves both")
