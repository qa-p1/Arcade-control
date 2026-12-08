#!/usr/bin/env python3
"""Measures the SPEC §8 budgets on the demo profile under the current display:
cold and warm show latency, window PSS per surface, hidden Keep ready PSS.
Usage: budgets.py <arcade-control binary>. Linux (X11) with xdotool."""
import atexit, json, os, statistics, subprocess, sys, tempfile, time

BIN = sys.argv[1]
HERE = os.path.dirname(os.path.abspath(__file__))


def profile(keep_ready=False):
    home = tempfile.mkdtemp()
    subprocess.run([sys.executable, os.path.join(HERE, "demo-home.py"), home], check=True)
    if keep_ready:
        p = home + "/config/arcade/control/settings.json"
        s = json.load(open(p)); s["keepReady"] = True; json.dump(s, open(p, "w"))
    return dict(os.environ, HOME=home, XDG_CONFIG_HOME=home + "/config", XDG_CACHE_HOME=home + "/cache",
                XDG_DATA_HOME=home + "/data", XDG_RUNTIME_DIR=home + "/run", ARCADE_CONTROL_NO_SCAN="1")


def visible():
    return subprocess.run(["xdotool", "search", "--onlyvisible", "--name", "Arcade Control"], capture_output=True).returncode == 0


STARTED = []


def start(args, env):
    # No stdout: a child left running must not hold the step's pipe (`| tee`) open.
    p = subprocess.Popen([BIN] + args, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                         stderr=subprocess.DEVNULL, start_new_session=True)
    STARTED.append(p)
    return p


@atexit.register
def stop_all():
    for p in STARTED:
        if p.poll() is None:
            p.kill()


STAGE = ["start"]


def wait(cond, limit=30.0):
    end = time.time() + limit
    while not cond():
        if time.time() > end:
            raise SystemExit(f"timed out: {STAGE[0]}")
        time.sleep(0.002)


def pss_mb(pid):
    for line in open(f"/proc/{pid}/smaps_rollup"):
        if line.startswith("Pss:"):
            return int(line.split()[1]) / 1024
    return 0.0


def cold(popup, n=8):
    out = []
    for _ in range(n):
        env = profile()
        t = time.perf_counter()
        STAGE[0] = f"cold {popup}: window"
        p = start(["--toggle", popup], env)
        wait(visible)
        out.append((time.perf_counter() - t) * 1000)
        STAGE[0] = f"cold {popup}: window gone after kill"
        p.kill(); p.wait(); wait(lambda: not visible())
    return out


def warm(n=8):
    env = profile(keep_ready=True)
    STAGE[0] = "warm: first window"
    p = start(["--toggle", "apps"], env)
    wait(visible)
    out, hidden = [], []
    for _ in range(n):
        time.sleep(0.8)
        STAGE[0] = "warm: hide on Escape"
        subprocess.run(["xdotool", "search", "--name", "Arcade Control", "windowfocus", "--sync", "key", "Escape"], capture_output=True)
        wait(lambda: not visible())
        time.sleep(1.5)
        hidden.append(pss_mb(p.pid))
        t = time.perf_counter()
        STAGE[0] = "warm: show again"
        start(["--toggle", "apps"], env)
        wait(visible)
        out.append((time.perf_counter() - t) * 1000)
    p.kill(); p.wait()
    return out, hidden


def window_pss(args, keys=None):
    env = profile()
    STAGE[0] = f"window PSS {' '.join(args)}"
    p = start(args, env)
    wait(visible)
    if keys:
        subprocess.run(["xdotool", "search", "--name", "Arcade Control", "windowfocus", "--sync", "key"] + keys, capture_output=True)
    time.sleep(4)
    v = pss_mb(p.pid)
    p.kill(); p.wait(); wait(lambda: not visible())
    return v


def fmt(xs):
    xs = sorted(xs)
    return f"median {statistics.median(xs):.0f} ms, p90 {xs[max(0, int(len(xs) * 0.9) - 1)]:.0f} ms"


r = {
    "cold apps": fmt(cold("apps")),
    "cold processes": fmt(cold("processes")),
}
w, h = warm()
r["warm (Keep ready)"] = fmt(w)
r["hidden Keep ready PSS"] = f"{statistics.median(h):.1f} MB"
r["PSS apps popup"] = f"{window_pss(['--toggle', 'apps']):.1f} MB"
r["PSS processes popup"] = f"{window_pss(['--toggle', 'processes']):.1f} MB"
r["PSS full app + Storage"] = f"{window_pss(['--show', 'storage']):.1f} MB"
for k, v in r.items():
    print(f"{k}: {v}")
