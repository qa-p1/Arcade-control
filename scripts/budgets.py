#!/usr/bin/env python3
"""Measures the SPEC §8 budgets on the demo profile under the current display:
cold and warm show latency (Keep ready, and the 60 s warm grace after a close), window PSS per surface, hidden
Keep ready and warm-grace PSS.
Usage: budgets.py <arcade-control binary>. Linux (X11) with xdotool."""
import atexit, json, os, signal, statistics, subprocess, sys, tempfile, time

BIN = sys.argv[1]
HERE = os.path.dirname(os.path.abspath(__file__))


def profile(keep_ready=False):
    home = tempfile.mkdtemp()
    subprocess.run([sys.executable, os.path.join(HERE, "demo-home.py"), home], check=True)
    if keep_ready:
        p = home + "/config/arcade/control/settings.json"
        s = json.load(open(p)); s["keepReady"] = True; json.dump(s, open(p, "w"))
    os.makedirs(home + "/run", mode=0o700, exist_ok=True)
    return dict(os.environ, HOME=home, XDG_CONFIG_HOME=home + "/config", XDG_CACHE_HOME=home + "/cache",
                XDG_DATA_HOME=home + "/data", XDG_RUNTIME_DIR=home + "/run", ARCADE_CONTROL_NO_SCAN="1")


def windows(p):
    """The instance's own visible windows: a window left over from an earlier stage never counts."""
    r = subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(p.pid)], capture_output=True, text=True)
    return r.stdout.split()


def visible(p):
    return bool(windows(p))


def keys_to(p, keys):
    for w in windows(p)[:1]:
        subprocess.run(["xdotool", "windowfocus", "--sync", w, "key", "--window", w] + keys, capture_output=True)


STARTED = []
LOG = os.path.join(tempfile.mkdtemp(), "control.log")


def start(args, env):
    # Output goes to a file, never the step's pipe: a child left running must not hold `| tee` open.
    p = subprocess.Popen([BIN] + args, env=env, stdin=subprocess.DEVNULL, stdout=open(LOG, "ab"),
                         stderr=subprocess.STDOUT, start_new_session=True)
    STARTED.append(p)
    return p


def stop(p):
    """Kills the instance and everything it started, and reaps it."""
    try:
        os.killpg(p.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    p.wait()


@atexit.register
def stop_all():
    for p in STARTED:
        if p.poll() is None:
            stop(p)


STAGE = ["start"]


def wait(cond, limit=30.0):
    end = time.time() + limit
    while not cond():
        if time.time() > end:
            tail = open(LOG, errors="replace").read()[-2000:] if os.path.exists(LOG) else ""
            raise SystemExit(f"timed out: {STAGE[0]}\n--- Control's output ---\n{tail}")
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
        wait(lambda: visible(p))
        out.append((time.perf_counter() - t) * 1000)
        stop(p)
    return out


def warm(n=8, keep_ready=True):
    env = profile(keep_ready=keep_ready)
    STAGE[0] = "warm: first window"
    p = start(["--toggle", "apps"], env)
    wait(lambda: visible(p))
    out, hidden = [], []
    for _ in range(n):
        time.sleep(0.8)
        STAGE[0] = "warm: hide on Escape"
        keys_to(p, ["Escape"])
        wait(lambda: not visible(p))
        time.sleep(1.5)
        hidden.append(pss_mb(p.pid))
        t = time.perf_counter()
        STAGE[0] = "warm: show again"
        start(["--toggle", "apps"], env)
        wait(lambda: visible(p))
        out.append((time.perf_counter() - t) * 1000)
    stop(p)
    return out, hidden


def window_pss(args, keys=None):
    env = profile()
    STAGE[0] = f"window PSS {' '.join(args)}"
    p = start(args, env)
    wait(lambda: visible(p))
    if keys:
        keys_to(p, keys)
    time.sleep(4)
    v = pss_mb(p.pid)
    stop(p)
    return v


def fmt(xs):
    xs = sorted(xs)
    return f"median {statistics.median(xs):.0f} ms, p90 {xs[max(0, int(len(xs) * 0.9) - 1)]:.0f} ms"


# One unmeasured start first: the runner's first run of the binary pays one-time costs (page cache, shader and
# font caches) that no later show does.
STAGE[0] = "warm-up start"
first = start(["--toggle", "apps"], profile())
wait(lambda: visible(first), 90.0)
stop(first)

r = {
    "cold apps": fmt(cold("apps")),
    "cold processes": fmt(cold("processes")),
}
w, h = warm()
r["warm (Keep ready)"] = fmt(w)
r["hidden Keep ready PSS"] = f"{statistics.median(h):.1f} MB"
# Without Keep ready: each show lands inside the warm grace of the close before it.
w, h = warm(keep_ready=False)
r["warm (within the grace after a close)"] = fmt(w)
r["hidden during the warm grace PSS"] = f"{statistics.median(h):.1f} MB"
r["PSS apps popup"] = f"{window_pss(['--toggle', 'apps']):.1f} MB"
r["PSS processes popup"] = f"{window_pss(['--toggle', 'processes']):.1f} MB"
r["PSS full app + Storage"] = f"{window_pss(['--show', 'storage']):.1f} MB"
for k, v in r.items():
    print(f"{k}: {v}")
