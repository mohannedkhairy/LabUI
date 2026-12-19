"""Isolated GitHub-hosted runner check of the 0.1.0 release candidate."""
import ctypes
import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import time
from urllib.request import urlopen

import psutil

sys.stdout.reconfigure(errors="backslashreplace")
kind, digest = sys.argv[1:]
installer, = [p.resolve() for p in (Path("packages") / kind).glob("LabUI*") if p.is_file()]
assert hashlib.sha256(installer.read_bytes()).hexdigest() == digest
print("Verified", installer.name)
root = Path(tempfile.mkdtemp(prefix="LabUI Test ")).resolve()
if kind == "dmg":
    mount = root / "disk"
    sp.run(["hdiutil", "attach", "-readonly", "-nobrowse", "-mountpoint", mount, installer], check=True)
    # Use a real install path. macOS /var is a symlink, which Tauri
    # intentionally refuses when locating bundled resources.
    app = Path.home() / "Applications/LabUI.app"
    app.parent.mkdir(exist_ok=True)
    sp.run(["ditto", mount / "LabUI.app", app], check=True)
    sp.run(["hdiutil", "detach", mount], check=True)
    bins = app / "Contents/MacOS"
    res = app / "Contents/Resources"
    ort = res / "onnxruntime/libonnxruntime.dylib"
else:
    if kind == "msi":
        sp.run(["msiexec", "/i", installer, "/qn", "/norestart"], check=True, timeout=180)
    else:
        sp.run([installer, "/S"], check=True, timeout=180)
    bins, = [p for key in ("ProgramFiles", "LOCALAPPDATA", "ProgramFiles(x86)")
             for p in [Path(os.environ[key]) / "LabUI"] if (p / "labui-engine.exe").exists()]
    res = bins
    ort = res / "onnxruntime/onnxruntime.dll"
    if not (os.getenv("HOME") or os.getenv("XDG_CONFIG_HOME")):
        print("WARNING: shell config defaults to the working directory.")

print("Installed in", bins)
assert (res / "spa/index.html").is_file()
assert (res / "writing-standards/nanobubble-paper-writer/SKILL.md").is_file()
assert ctypes.CDLL(str(ort)).OrtGetApiBase()
print("Loaded bundled ONNX Runtime")
desktop = bins / ("labui-desktop" if kind == "dmg" else "labui-desktop.exe")
cfg = root / "labui-desktop/config.json"
cfg.parent.mkdir()
library = root / "Demo library"
library.mkdir()
cfg.write_text(json.dumps(dict(adopted=True, standalone=True, allow_writes=True,
                               data_dir=str(library), minimize_to_tray=False)))
for attempt in range(2):
    app = psutil.Popen([str(desktop)], env=dict(os.environ, XDG_CONFIG_HOME=str(root)))
    try:
        for i in range(120):
            assert app.poll() is None, f"shell exited: {app.returncode}"
            engines = [p for p in app.children() if p.name().startswith("labui-engine")]
            if engines:
                pid = engines[0].pid
                if kind == "dmg":
                    out = sp.run(["lsof", "-a", "-p", str(pid), "-iTCP", "-sTCP:LISTEN", "-Fn", "-P", "-n"],
                                 capture_output=True, text=True).stdout
                    ports = [int(s.split(":")[-1]) for s in out.splitlines() if s.startswith("n127.0.0.1:")]
                else:
                    ports = [c.laddr.port for c in engines[0].net_connections(kind="tcp") if c.status == "LISTEN"]
                if ports:
                    with urlopen(f"http://127.0.0.1:{ports[0]}/", timeout=5) as response:
                        assert b'id="root"' in response.read()
                    time.sleep(3)
                    assert app.poll() is None and engines[0].is_running()
                    print(f"Launch {attempt+1}: desktop + engine + frontend OK")
                    if kind == "dmg" and attempt == 1:
                        sp.run(["screencapture", "-x", "desktop.png"], check=False)
                    break
            time.sleep(.25)
        else:
            raise RuntimeError("No active engine listener")
    finally:
        if app.poll() is None:
            app.kill()
            app.wait(timeout=10)
    engines[0].wait(timeout=15)
    print("Engine exited after shell shutdown")

if kind != "dmg":
    from pywinauto import Desktop
    ui = Desktop(backend="uia")
    shell = psutil.Popen([str(desktop)], cwd=root, env=dict(os.environ, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--force-renderer-accessibility"))
    try:
        setup = ui.window(title_re="LabUI .*Setup", process=shell.pid)
        setup.wait("visible", timeout=30)
        start = setup.child_window(title="Start fresh", control_type="Button")
        start.wait("enabled", timeout=25)
        start.invoke()
        main = ui.window(title="LabUI", process=shell.pid)
        main.wait("visible", timeout=30)
        if (root / ".config/labui-desktop/config.json").exists():
            print("::warning::Setup saved its config in the working directory, not the user profile.")
        main.set_focus()
        for attempt in range(30):
            time.sleep(1)
            names = [w.window_text() for w in main.wrapper_object().descendants() if w.window_text()]
            if any("Engine ready" in text for text in names):
                print("Wizard -> Start fresh -> Engine ready")
                break
        print("Window controls:", names[:45])
        main.capture_as_image().save("wizard.png")
        started = any("Dashboard" in text for text in names)
        if not started:
            print("::warning::Review the captured client area; no accessible dashboard label")
        assert not any("Engine unreachable" in text for text in names)
        assert any(p.name().startswith("labui-engine") for p in shell.children())
    finally:
        if shell.poll() is None:
            children = shell.children()
            shell.kill()
            shell.wait(timeout=10)
            for child in children:
                if child.is_running() and child.name().startswith("labui-engine"):
                    child.wait(timeout=15)
    shell = psutil.Popen([str(desktop)], cwd=root)
    try:
        main = ui.window(title="LabUI", process=shell.pid)
        main.wait("visible", timeout=30)
        time.sleep(6)
        main.set_focus()
        time.sleep(1)
        main.capture_as_image().save("desktop.png")
        names = [w.window_text() for w in main.wrapper_object().descendants() if w.window_text()]
        print("Relaunch:", names[:35])
        assert "Dashboard" in names
    finally:
        if shell.poll() is None:
            shell.kill()
    assert started, "The dashboard did not render after Start fresh. Compare wizard.png with desktop.png."
