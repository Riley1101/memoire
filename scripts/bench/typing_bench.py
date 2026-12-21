#!/usr/bin/env python3
"""Typing cost per key and backlog, measured from outside the app.

Linux and Hyprland only (hyprctl, wtype); it types into the focused window,
so leave the machine alone while it runs. Results are in docs/gpui-rewrite.md
("Typing in long writings"). Fresh HOME per run, open the article from the command line, Ctrl+End, a 3 s
idle baseline, 200 characters in one `wtype -d 40` call at the end, then CPU
of the process tree from first key to idle (minus baseline) / 200, and the
backlog from the last key sent until the tree stays under 5% of a core for
0.6 s. The saved file is checked for the typed text.

  typing_bench.py --label gpui --bin target/release/memoire --runs 3 \
      --words 1000 10000 50000 100000 200000 400000

KEEP_LOG=<file> keeps the app's stderr from the last run.
"""

import argparse, json, os, random, shutil, signal, statistics, subprocess, sys, tempfile, time

CLK = os.sysconf("SC_CLK_TCK")
TYPED = ("the quick brown fox jumps over the lazy dog " * 6)[:200]
assert len(TYPED) == 200


def article(words, seed=7):
    rng = random.Random(seed)
    vocab = ("river stone light window quiet morning letter garden road winter "
             "house voice shadow paper table field music city train autumn "
             "she he they walked remembered carried opened waited turned "
             "slowly almost never again under across between without").split()
    out, n, chapter = [], 0, 0
    while n < words:
        if n // 2000 >= chapter:
            chapter += 1
            out.append(f"# Chapter {chapter}\n")
            n += 2
        r = rng.random()
        if r < 0.06:
            items = [" ".join(rng.choice(vocab) for _ in range(6)) for _ in range(3)]
            out.append("\n".join(f"- {i}" for i in items) + "\n")
            n += 18
        elif r < 0.10:
            q = " ".join(rng.choice(vocab) for _ in range(25))
            out.append(f"> {q.capitalize()}.\n")
            n += 25
        else:
            k = rng.randint(30, 60)
            w = [rng.choice(vocab) for _ in range(k)]
            w[rng.randrange(k)] = f"**{w[rng.randrange(k)]}**"
            w[rng.randrange(k)] = f"*{w[rng.randrange(k)]}*"
            out.append(" ".join(w).capitalize() + ".\n")
            n += k
    return "\n".join(out)


def tree(root):
    kids = {}
    for e in os.listdir("/proc"):
        if e.isdigit():
            try:
                s = open(f"/proc/{e}/stat").read()
            except OSError:
                continue
            kids.setdefault(int(s[s.rfind(")") + 2:].split()[1]), []).append(int(e))
    out, todo = [], [root]
    while todo:
        p = todo.pop()
        out.append(p)
        todo += kids.get(p, [])
    return out


def ticks(root):
    t = 0
    for p in tree(root):
        try:
            f = open(f"/proc/{p}/stat").read()
            f = f[f.rfind(")") + 2:].split()
            t += int(f[11]) + int(f[12])
        except OSError:
            pass
    return t


def hypr(*a):
    return json.loads(subprocess.check_output(["hyprctl", *a, "-j"]))


def active_pid():
    try:
        return hypr("activewindow").get("pid")
    except Exception:
        return None


def wait_idle(pid, limit=1200, quiet=0.6, thresh=0.05, step=0.2):
    """Seconds (monotonic) at which a quiet window of `quiet` s began."""
    need = int(round(quiet / step))
    hist = []
    end = time.monotonic() + limit
    while time.monotonic() < end:
        a, t = ticks(pid), time.monotonic()
        time.sleep(step)
        b, u = ticks(pid), time.monotonic()
        hist.append((t, (b - a) / CLK / (u - t)))
        tail = hist[-need:]
        if len(tail) == need and all(c < thresh for _, c in tail):
            return tail[0][0], ticks(pid)
    raise TimeoutError("never idle")


def run(binary, words, text):
    home = tempfile.mkdtemp(prefix="tb-")
    env = dict(os.environ, HOME=home)
    for k, d in [("XDG_CONFIG_HOME", ".config"), ("XDG_DATA_HOME", ".local/share"),
                 ("XDG_CACHE_HOME", ".cache"), ("XDG_STATE_HOME", ".local/state")]:
        env[k] = os.path.join(home, d)
    path = os.path.join(home, "article.md")
    open(path, "w").write(text)
    proc = subprocess.Popen([binary, path], env=env, stdout=subprocess.DEVNULL,
                            stderr=open(os.path.join(home, "stderr.log"), "w"),
                            start_new_session=True)
    try:
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            if any(c.get("pid") == proc.pid for c in hypr("clients")):
                break
            time.sleep(0.2)
        else:
            raise RuntimeError("no window")
        subprocess.run(["hyprctl", "dispatch", "focuswindow", f"pid:{proc.pid}"],
                       stdout=subprocess.DEVNULL)
        time.sleep(1.5)
        wait_idle(proc.pid, limit=120)
        if active_pid() != proc.pid:
            raise RuntimeError("app not focused")
        subprocess.run(["wtype", "-M", "ctrl", "-k", "End", "-m", "ctrl"])
        wait_idle(proc.pid, limit=120)
        a = ticks(proc.pid)
        time.sleep(3)
        base = (ticks(proc.pid) - a) / CLK / 3
        if active_pid() != proc.pid:
            raise RuntimeError("app lost focus before typing")
        t0, k0 = time.monotonic(), ticks(proc.pid)
        subprocess.run(["wtype", "-d", "40", TYPED])
        t_last = time.monotonic()
        focused = active_pid() == proc.pid
        t_idle, k1 = wait_idle(proc.pid)
        cpu = (k1 - k0) / CLK - base * (t_idle - t0)
        backlog = max(0.0, t_idle - t_last)
        time.sleep(3.5)  # autosave fires 2 s after the last change
        saved = TYPED.strip() in open(path).read()
        return dict(cpu_ms_per_key=cpu / 200 * 1000, backlog_s=backlog,
                    saved=saved, focused=focused, base_pct=base * 100)
    finally:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        proc.wait()
        if os.environ.get("KEEP_LOG"):
            shutil.copy(os.path.join(home, "stderr.log"), os.environ["KEEP_LOG"])
        shutil.rmtree(home, ignore_errors=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--label", required=True)
    ap.add_argument("--bin", required=True)
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--words", type=int, nargs="+", required=True)
    o = ap.parse_args()
    binary = os.path.abspath(o.bin)
    for w in o.words:
        text = article(w)
        results = []
        for i in range(o.runs):
            try:
                r = run(binary, w, text)
            except Exception as e:
                print(f"{o.label},{w},run{i},ERROR,{e}", flush=True)
                if "focus" in str(e):
                    sys.exit(2)
                continue
            results.append(r)
            print(f"{o.label},{w},run{i},{r['cpu_ms_per_key']:.1f}ms,{r['backlog_s']:.2f}s,"
                  f"saved={r['saved']},focused={r['focused']},base={r['base_pct']:.1f}%", flush=True)
            if not r["focused"]:
                sys.exit(2)
        if results:
            m = lambda k: statistics.median(r[k] for r in results)
            print(f"MEDIAN {o.label} {w} words ({len(text)//1024} KB): "
                  f"{m('cpu_ms_per_key'):.1f} ms/key, backlog {m('backlog_s'):.2f} s, "
                  f"all saved={all(r['saved'] for r in results)}", flush=True)


if __name__ == "__main__":
    main()
