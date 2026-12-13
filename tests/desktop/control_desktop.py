#!/usr/bin/env python3
"""Tier 1 (headless Hyprland, Arcade Link's desktop harness) for Arcade Control.

    control_desktop.py <AppImage>

On the demo profile (scripts/demo-home.py, opened from its cache with ARCADE_CONTROL_NO_SCAN), with the shortcut
keeper running as it does after login:
  * the keeper binds both shortcuts at run time and floats, sizes and centres the popups (nothing in the config);
  * each popup opens with --toggle (what the bound keys run), and the shortcut again closes it (UI-1);
  * the popup rule: it stays open when the pointer leaves it and when another window takes the focus (UI-1);
  * the Escape ladder (UI-2), every step read back from --status: review → details → list → clear search → close,
    and full app → popup → close; Ctrl+Enter grows and shrinks the same window keeping the search;
  * resident on Linux (1.2): closing the window keeps Control running in the tray with its shortcuts held, past the
    on-demand grace (shortened here with ARCADE_CONTROL_WARM_SECS); `--quit` (the tray's Quit) ends it.
Exit 0 when every check passes, 1 otherwise. It runs in CI through Link's desktop-e2e workflow.
"""
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, ".arcade-link/tools/desktop")
from arcade_desktop import Desktop  # noqa: E402

CLASS = "dev.arcade.Control"
WARM = 3  # seconds Control stays warm after its window closes (60 by default)
d = Desktop()
home = Path(tempfile.mkdtemp(prefix="control-desktop-"))
subprocess.run([sys.executable, "scripts/demo-home.py", str(home)], check=True)
app = str(home / "Arcade-Control.AppImage")
shutil.copy2(sys.argv[1], app)
os.chmod(app, 0o755)
env = {**os.environ, "HOME": str(home), "XDG_CONFIG_HOME": str(home / "config"), "XDG_CACHE_HOME": str(home / "cache"),
       "XDG_DATA_HOME": str(home / "data"), "ARCADE_CONTROL_NO_SCAN": "1", "ARCADE_NO_INSTALL_PROMPT": "1",
       "ARCADE_CONTROL_WARM_SECS": str(WARM)}
log = open(d.artifact("control.log"), "wb")
results = []


def run(*args, timeout=30):
    return subprocess.run([app, *args], env=env, capture_output=True, text=True, timeout=timeout)


def start(*args):
    return subprocess.Popen([app, *args], env=env, stdout=log, stderr=subprocess.STDOUT)


def check(name, ok, detail=""):
    status = "PASS" if ok else "FAIL"
    if not ok:
        # Artifact names may not hold : " < > | * ? or CR/LF, so keep letters, digits and dashes only.
        d.screenshot(re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")[:60])
    results.append((status, name, detail))
    print(f"{status} {name}{': ' + str(detail) if detail else ''}", flush=True)
    return ok


def status():
    out = run("--status")
    try:
        return json.loads(out.stdout)
    except ValueError:
        return {}


def ui():
    return status().get("ui") or {}


def window():
    return d.find_window(cls=CLASS)


def wait_ui(pred, what, timeout=8):
    try:
        return d.wait(lambda: pred(ui()), timeout, what)
    except Exception:
        return None


def key(mods, k, settle=0.35):
    w = window()
    d.send_shortcut(w["address"] if w else None, mods, k)
    time.sleep(settle)


def type_text(text):
    for ch in text:
        key("", ch, 0.08)
    time.sleep(0.5)


def closed_but_warm(timeout=WARM - 1):
    """The window is gone and the process still answers: the next show skips the cold start."""
    try:
        d.wait(lambda: window() is None, timeout, "the window to close")
    except Exception:
        return False
    s = status()
    return s.get("running") is True and (s.get("ui") or {}).get("visible") is False


def closed_and_resident(timeout=WARM + 2):
    """The window is gone and Control stays in the tray: still answering, hidden."""
    try:
        d.wait(lambda: window() is None, timeout, "the window to close")
    except Exception:
        return False
    s = status()
    return s.get("running") is True and (s.get("ui") or {}).get("visible") is False


def closed_and_exited(timeout=WARM + 8):
    try:
        d.wait(lambda: window() is None and status().get("running") is False, timeout, "Control to exit")
        return True
    except Exception:
        return False


def placed_as_popup(w):
    return w and w.get("floating") and tuple(w.get("size", [0, 0])) == (880, 540)


keeper = start("--keeper")
try:
    # --- runtime binds (UI-4) ----------------------------------------------------------------------------------
    def binds():
        try:
            return json.loads(d.hyprctl("-j", "binds"))
        except ValueError:
            return []

    # Lua binds are listed as `__lua` with a reference number: the keeper names them in their description.
    def ours(b):
        return b.get("description", "").startswith("Arcade Control:") or (b.get("dispatcher") == "exec" and "--toggle" in b.get("arg", ""))

    try:
        # Both: the keeper binds the apps popup, then the processes popup, one call each.
        bound = d.wait(lambda: (lambda o: o if len(o) >= 2 else None)([b for b in binds() if ours(b)]), 15, "keeper binds")
    except Exception:
        Path(d.artifact("binds.json")).write_text(json.dumps(binds(), indent=1))
        bound = [b for b in binds() if ours(b)]
    check("keeper binds both popups at run time", len(bound) >= 2, [b.get("key") for b in bound])

    # --- apps popup: open, placement, popup rule --------------------------------------------------------------
    start("--toggle", "apps")
    w = d.wait_window(cls=CLASS)
    check("apps popup opens with --toggle apps", wait_ui(lambda u: u.get("visible") and u.get("shape") == "apps", "apps popup") is not None)
    try:
        w = d.wait(lambda: placed_as_popup(window()) and window(), 8, "popup placement")
    except Exception:
        w = window()
    mon = next(m for m in d.monitors() if m.get("focused")) if d.monitors() else None
    if mon and w:
        cx = w["at"][0] + w["size"][0] / 2 - mon["x"]
        cy = w["at"][1] + w["size"][1] / 2 - mon["y"]
        check("popup is floating, 880×540, centred", placed_as_popup(w) and abs(cx - mon["width"] / 2) < 40 and abs(cy - mon["height"] / 2) < 40,
              {"at": w["at"], "size": w["size"]})
    d.pointer_move(5, 5)
    time.sleep(0.6)
    check("popup stays open when the pointer leaves it", ui().get("visible") is True)
    foot = subprocess.Popen(["foot", "--app-id", "control-other", "sleep", "300"], stdout=log, stderr=subprocess.STDOUT)
    other = d.wait_window(cls="control-other")
    d.focus(other["address"])
    time.sleep(0.8)
    check("popup stays open when another window takes the focus", ui().get("visible") is True)
    d.focus(window()["address"])
    time.sleep(0.4)

    # --- the Escape ladder in the apps popup --------------------------------------------------------------------
    type_text("disc")
    check("typing searches", wait_ui(lambda u: u.get("query") == "disc" and u.get("rows", 0) >= 1, "query") is not None, ui())
    key("", "Return")
    check("Enter opens the details", ui().get("pane") == "details", ui())
    key("", "Delete")
    check("Delete opens the uninstall review", ui().get("pane") == "review", ui())
    key("", "Escape")
    check("Escape: review → details", ui().get("pane") == "details", ui())
    key("", "Escape")
    check("Escape: details → list", ui().get("pane") == "live" and ui().get("query") == "disc", ui())
    key("CTRL", "Return")
    check("Ctrl+Enter grows into the full app, keeping the search", ui().get("shape") == "full" and ui().get("query") == "disc", ui())
    key("CTRL", "Return")
    check("Ctrl+Enter shrinks back to the apps popup", ui().get("shape") == "apps", ui())
    key("", "Escape")
    check("Escape: clears the search", ui().get("query") == "" and ui().get("visible") is True, ui())
    key("", "Escape", 0.1)
    check("Escape on the empty popup closes it and Control stays warm", closed_but_warm())
    time.sleep(WARM + 2)
    s = status()
    check("past the on-demand grace Control stays in the tray", s.get("running") is True and (s.get("ui") or {}).get("visible") is False, s)

    # --- the shortcut again closes it (UI-1) ----------------------------------------------------------------------
    start("--toggle", "apps")
    wait_ui(lambda u: u.get("visible"), "apps popup again")
    run("--toggle", "apps")
    check("the shortcut again closes the popup", closed_and_resident())

    # --- processes popup (the bound key runs in the compositor's environment, not this profile: --toggle here) ---
    start("--toggle", "processes")
    opened = wait_ui(lambda u: u.get("visible") and u.get("shape") == "processes", "processes popup", 10)
    check("processes popup opens with --toggle processes", opened is not None)
    check("processes popup lists processes", wait_ui(lambda u: u.get("rows", 0) > 0, "process rows", 6) is not None, ui())
    key("CTRL", "3")
    check("Ctrl+3 opens a full-app section", ui().get("shape") == "full", ui())
    key("", "Escape")
    check("Escape: full app → popup", ui().get("shape") in ("apps", "processes") and ui().get("visible") is True, ui())
    key("", "Escape")
    check("Escape on the empty processes popup closes it", closed_and_resident())

    # --- the full app from the launcher ----------------------------------------------------------------------------
    start()
    check("the launcher opens the full app", wait_ui(lambda u: u.get("visible") and u.get("shape") == "full", "full app") is not None, ui())

    # Logs: Enter opens the whole line, Escape closes it before anything else.
    key("CTRL", "9")
    check("Ctrl+9 opens Logs", wait_ui(lambda u: u.get("page") == "logs", "logs page") is not None, ui())
    if wait_ui(lambda u: u.get("rows", 0) > 0, "log lines", 8) is not None:
        key("", "Return")
        check("Enter opens the whole log line", ui().get("lineOpen") is True, ui())
        key("", "Escape")
        check("Escape: open line → log list", ui().get("lineOpen") is False and ui().get("shape") == "full", ui())
    else:
        print("NOTE logs: no readable lines on this runner; the line checks did not run", flush=True)
    # Discover: Enter on an app opens its install review full-page; Escape goes back to the cards.
    key("CTRL", "3")
    check("Ctrl+3 opens Discover", wait_ui(lambda u: u.get("page") == "discover" and u.get("rows", 0) > 0, "discover cards") is not None, ui())
    type_text("obs")
    key("", "Return", 1.5)
    if ui().get("pane") == "review":
        check("Enter on a Discover card opens the install review", True)
        key("", "Escape")
        check("Escape: install review → Discover", ui().get("pane") == "live" and ui().get("page") == "discover", ui())
    else:
        print("NOTE discover: no install offer for 'obs' on this profile; review checks did not run", ui(), flush=True)
    key("", "Escape")
    check("Escape clears the Discover search", ui().get("query") == "", ui())
    key("CTRL", "1")
    key("", "Escape")
    check("Escape: full app → apps popup", ui().get("shape") == "apps", ui())
    key("", "Escape")
    check("Escape closes it and Control stays in the tray", closed_and_resident())
    # Quit (the tray menu's Quit, or --quit) ends it.
    run("--quit")
    check("Quit ends Control", closed_and_exited())
    foot.kill()
finally:
    for p in (keeper,):
        p.terminate()
    subprocess.run(["pkill", "-f", app], check=False)
    log.close()

failed = [r for r in results if r[0] == "FAIL"]
print(f"{len(results) - len(failed)}/{len(results)} checks passed")
sys.exit(1 if failed else 0)
