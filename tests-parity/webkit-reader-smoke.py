"""Linux WebKitGTK reader smoke, using a completed desktop-smoke fixture ONLY.

Usage: python3 tests-parity/webkit-reader-smoke.py /tmp/opencode/desktop-smoke.XXX
Requires system PyGObject/GTK3/WebKit2 4.1 and an available GTK display. Uses an
offscreen window, an ephemeral WebKit profile and a separate read-only engine.
Never starts/restarts the user's desktop shell or opens its real library.
"""
import json
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import time
from urllib.request import Request, urlopen

import gi
gi.require_version("Gtk", "3.0")
gi.require_version("WebKit2", "4.1")
from gi.repository import GLib, Gtk, WebKit2  # noqa: E402

ROOT = Path(sys.argv[1]).resolve()
assert ROOT.parent == Path("/tmp/opencode") and ROOT.name.startswith("desktop-smoke.")
assert (ROOT / "library/papers/reader.pdf").is_file()
REPO = Path(__file__).resolve().parents[1]
with socket.socket() as sock:
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
token = secrets.token_hex(24)
base = f"http://127.0.0.1:{port}"
log = (ROOT / "webkit-engine.log").open("w")
engine = subprocess.Popen([
    str(REPO / "engine/target/debug/labui-engine"), "serve", "--standalone",
    "--data-dir", str(ROOT / "library"), "--port", str(port),
    "--token", token, "--spa", str(REPO / "frontend/dist"), "--watch-stdin",
], stdin=subprocess.PIPE, stdout=log, stderr=log, cwd=REPO)
try:
    for _ in range(200):
        try:
            with urlopen(Request(base + "/api/ready", headers={"Authorization": f"Bearer {token}"}), timeout=1) as r:
                ready = json.load(r)
                assert ready["allow_writes"] is False
                break
        except OSError:
            pass
        assert engine.poll() is None, f"Engine exited; see {ROOT / 'webkit-engine.log'}"
        time.sleep(.05)
    else:
        raise RuntimeError("Engine startup timed out")
    assert Gtk.init_check()[0], "No GTK display available"
    manager = WebKit2.UserContentManager()
    manager.add_script(WebKit2.UserScript.new(
        f"window.__LABUI__={{token:{json.dumps(token)}}};window.__readerErrors=[];"
        "window.addEventListener('error',e=>window.__readerErrors.push(e.message));"
        "window.addEventListener('unhandledrejection',e=>window.__readerErrors.push(String(e.reason)));",
        WebKit2.UserContentInjectedFrames.TOP_FRAME, WebKit2.UserScriptInjectionTime.START, None, None))
    view = WebKit2.WebView(web_context=WebKit2.WebContext.new_ephemeral(), user_content_manager=manager)
    # OffscreenWindow has no GL context. This is local to the test WebView,
    # not a desktop graphics setting or a workaround applied to the real app.
    view.get_settings().set_hardware_acceleration_policy(WebKit2.HardwareAccelerationPolicy.NEVER)
    window = Gtk.OffscreenWindow()
    window.set_default_size(1440, 1000)
    window.add(view)
    window.show_all()
    loop = GLib.MainLoop()
    result = {"ok": False}
    deadline = time.monotonic() + 30
    script = """JSON.stringify({
      visible:document.querySelector('.reader-page')?.style.visibility,
      text:document.querySelector('.textLayer')?.textContent,
      saved:document.querySelectorAll('.reader-item').length,
      image:!!document.querySelector('.reader-item img')?.naturalWidth,
      readonly:document.body.textContent.includes('Read-only library.'),
      writesDisabled:[...document.querySelectorAll('.reader-item button')].filter(b=>
        ['To note','Attach','Reattach','×'].includes(b.textContent)).every(b=>b.disabled),
      errors:window.__readerErrors,
      body:document.body.textContent.slice(-1600)
    })"""
    valid = lambda state: (state.get("visible") == "visible" and "A second page for saved clips." in (state.get("text") or "")
        and state["saved"] == 2 and state["image"] and state["readonly"] and state["writesDisabled"])

    def checked(webview, value, _data):
        try:
            state = json.loads(webview.evaluate_javascript_finish(value).to_string())
            result["state"] = state
            if valid(state):
                assert not state["errors"], state["errors"]
                result["ok"] = True
                loop.quit()
                return
        except Exception as exc:
            result["last_error"] = str(exc)
        if time.monotonic() > deadline:
            loop.quit()
        else:
            GLib.timeout_add(100, inspect)

    def inspect():
        view.evaluate_javascript(script, -1, None, None, None, checked, None)
        return False

    view.load_uri(base + "/research/paper/reader_fixture/view?page=2")
    GLib.timeout_add(100, inspect)
    watchdog = GLib.timeout_add_seconds(35, lambda: (loop.quit(), False)[1])
    loop.run()
    GLib.source_remove(watchdog)
    (ROOT / "webkit-reader.json").write_text(json.dumps(result, indent=2))
    assert result["ok"], f"WebKit reader failed: {ROOT / 'webkit-reader.json'}"
    print(f"PASS: WebKitGTK {WebKit2.get_major_version()}.{WebKit2.get_minor_version()} "
          "renders the authenticated PDF/text layer and saved image in read-only mode. "
           f"{ROOT / 'webkit-reader.json'}")
    result = {"ok": False}
    deadline = time.monotonic() + 30
    script = """JSON.stringify({
      panes:document.querySelectorAll('.review-pane-viewer').length,
      rendered:document.querySelectorAll('.review-rendered-page[style*="visible"]').length,
      text:document.body.textContent,
      readonly:document.body.textContent.includes('Read-only library.'),
      writesDisabled:[...document.querySelectorAll('.review-toolbar button')].filter(b=>
        ['Capture figure','Rectangle','Ellipse','Highlight','Save review'].includes(b.textContent)).every(b=>b.disabled),
      annotations:document.querySelectorAll('.review-mark-layer [role="button"]').length,
      errors:window.__readerErrors
    })"""
    valid = lambda state: (state.get("panes") == 2 and state.get("rendered", 0) >= 2
        and "Another window's note." in state.get("text", "") and state["readonly"]
        and state["writesDisabled"] and state.get("annotations", 0) >= 2)
    view.load_uri(base + "/review?paper_id=reader_fixture")
    GLib.timeout_add(100, inspect)
    watchdog = GLib.timeout_add_seconds(35, lambda: (loop.quit(), False)[1])
    loop.run()
    GLib.source_remove(watchdog)
    (ROOT / "webkit-review.json").write_text(json.dumps(result, indent=2))
    assert result["ok"], f"WebKit split review failed: {ROOT / 'webkit-review.json'}"
    print(f"PASS: WebKitGTK renders both continuous review panes, marks and notes with write controls disabled. {ROOT / 'webkit-review.json'}")
    window.destroy()
finally:
    engine.stdin.close()
    try:
        engine.wait(timeout=10)
    except subprocess.TimeoutExpired:
        engine.terminate()
        engine.wait(timeout=10)
    log.close()
