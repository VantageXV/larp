"""analyze.py: reports of linux/gtapc-bench.sh runs.

  analyze.py RUN_DIR [--scenes 'name:start-end,...']   RUN_DIR/report.md, graph.png, contact.jpg
  analyze.py --compare RUN_A RUN_B [OUT_DIR]           OUT_DIR (default RUN_B/compare-<A>)/compare.md
                                                       + side-by-side.jpg (matched-time screenshots)

Inputs in RUN_DIR: play.log; frames.csv (+ frames.csv.gpu.csv) from LARP_FRAME_LOG, a row per present
(without it the stats come from the 5 s windows of the log's frame lines); events.txt (screenshot
times); shots/*.jpg.

Times: the world starts at larp's `world starts` line (the title's first in-game tick; a loading
card still shows then). The scene bounds are the VIctory-era ones (arrest 0-40, prison 40-103,
jason 103-111, map 111-134, boat cutscene 134-249, plane 249-276, boat gameplay 277+), counted
from the ANCHOR: the first frame line of 500 draws or more after the world start (VIctory's own
world marker; ~16 s after `world starts` in b0, checked against b0's screenshots and draw counts).
"loading card" is world start -> anchor. Override with --scenes or RUN_DIR/scenes.txt
('name:start-end' relative to the anchor, comma or newline separated, empty end = open).

Per scene and the whole run (from the anchor): frames, average fps (frames / time), 1 % low and
0.1 % low (fps at the 99th / 99.9th percentile frame time), median/p95/p99 ms, worst frame (ms, UTC
time, seconds since anchor, pipeline wait in it), frames >= 33.4 / 100 / 1000 ms; the average frame's
breakdown (mean `card phase:` ms per queue, `card cpu:` fields, `card pipe:` pipeline waits) and
the worst frame's (the `card worst:` rows: the slowest present interval of each 5 s window with
the card's time by phase of the work that landed in it and the title threads' pipeline waits).

Run: nix-shell -p 'python3.withPackages(p:[p.matplotlib])' --run 'python3 -I linux/bench/analyze.py RUN_DIR'
"""

import csv
import math
import os
import re
import sys
from collections import defaultdict
from datetime import datetime, timezone

VICTORY_SCENES = [
    ("arrest intro", 0, 40),
    ("prison", 40, 103),
    ("jason intro", 103, 111),
    ("map intro", 111, 134),
    ("boat cutscene", 134, 249),
    ("plane cutscene", 249, 276),
    ("boat gameplay", 277, 1e9),
]
ANCHOR_DRAWS = 500

ANSI = re.compile(r"\x1b\[[0-9;]*m")
LINE = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?)Z\s+(\w+)\s+(\S+?):\s(.*)$")
PRESENTS = re.compile(
    r"times between presents over (\d+) frames: shortest ([\d.]+) ms, median ([\d.]+), 95th percentile ([\d.]+), "
    r"99th ([\d.]+), longest ([\d.]+); change from one to the next: median ([\d.]+) ms, 95th percentile ([\d.]+), "
    r"largest ([\d.]+)(?:; at or over 33.4 ms: (\d+), 100 ms: (\d+), 1000 ms: (\d+); the longest of 100 ms or more: \[([^\]]*)\])?"
)
FPS = re.compile(
    r"^([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) ms preparing: copies ([\d.]+) ms ([\d.]+) MB; ([\d.]+) ms on the GPU; "
    r"([\d.]+) ms copying back [\d.]+ MB\), (\d+) draws/frame; dropped per frame: (\d+) without a host pipeline \((\d+) being made\)"
)
KV = re.compile(r"(\w+)=(\"[^\"]*\"|\S+)")


def ts(s):
    return datetime.fromisoformat(s).replace(tzinfo=timezone.utc).timestamp()


def utc(t):
    return datetime.fromtimestamp(t, timezone.utc).strftime("%H:%M:%S.%f")[:-3]


def kv(text):
    return {k: v.strip('"') for k, v in KV.findall(text)}


def num(d, k):
    try:
        return float(d.get(k, 0))
    except ValueError:
        return 0.0


# ---------------------------------------------------------------- parsing


# The free-text line ahead of each `card frame:` row: the mode, and what the timestamps cost (timestamps taken and
# ResolveQueryData calls a frame; larp builds before cardlite have neither).
CARD_COST = re.compile(r"the card's time by what ran \(LARP_CARD_TIMES=?(\w*)\)")
CARD_STAMPS = re.compile(r"([\d.]+) timestamps taken, ([\d.]+) read-backs")


def parse_log(path):
    d = dict(windows=[], fps=[], cards=[], worsts=[], pipes=[], world=None, prewarm=None, card_cost=[])
    card = worst = None
    prev_t = None
    with open(path, errors="replace") as f:
        for raw in f:
            m = LINE.match(ANSI.sub("", raw.rstrip("\n")))
            if not m:
                continue
            t, level, module, msg = ts(m.group(1)), m.group(2), m.group(3), m.group(4)
            if d["world"] is None and msg.startswith("world starts"):
                d["world"] = t
                continue
            p = PRESENTS.search(msg)
            if p:
                g = p.groups()
                w = dict(t=t, dt=(t - prev_t) if prev_t else None, n=int(g[0]), median=float(g[2]), p95=float(g[3]),
                         p99=float(g[4]), longest=float(g[5]), exact=g[9] is not None)
                if w["exact"]:
                    w.update(c33=int(g[9]), c100=int(g[10]), c1000=int(g[11]),
                             longs=[float(x) for x in g[12].split(",") if x.strip()])
                else:
                    w.update(c33=None, c100=None, c1000=None, longs=[w["longest"]] if w["longest"] >= 100 else [])
                prev_t = t
                d["windows"].append(w)
                continue
            fm = FPS.match(msg)
            if fm and module.startswith("larp_gpu::host"):
                g = fm.groups()
                d["fps"].append(dict(t=t, fps=float(g[0]), ms=float(g[1]), prep=float(g[2]), gpu=float(g[5]),
                                     draws=int(g[7]), dropped=int(g[8]), being_made=int(g[9])))
                continue
            cc = CARD_COST.match(msg)
            if cc:
                sm = CARD_STAMPS.search(msg)
                d["card_cost"].append(dict(t=t, mode=cc.group(1) or "1", stamps=float(sm.group(1)) if sm else None,
                                           resolves=float(sm.group(2)) if sm else None))
                continue
            if msg.startswith("card frame:"):
                card = dict(t=t, frame=kv(msg[11:]), phases={}, cpu={}, pipe={})
                d["cards"].append(card)
                continue
            if msg.startswith("card phase:") and card is not None:
                r = kv(msg[11:])
                card["phases"][(r.get("queue", "?"), r.get("name", "?"))] = num(r, "ms")
                continue
            if msg.startswith("card cpu:") and card is not None:
                card["cpu"] = {k: float(v) for k, v in kv(msg[9:]).items()}
                continue
            if msg.startswith("card pipe:") and card is not None:
                card["pipe"] = {k: float(v) for k, v in kv(msg[10:]).items()}
                continue
            if msg.startswith("card worst:"):
                worst = dict(t=t, **{k: float(v) for k, v in kv(msg[11:]).items()}, phases=[])
                d["worsts"].append(worst)
                continue
            if msg.startswith("card worst phase:") and worst is not None:
                r = kv(msg[17:])
                worst["phases"].append((r.get("queue", "?"), r.get("name", "?"), num(r, "ms")))
                continue
            if "every queued one is made" in msg:
                d["prewarm"] = (t, msg)
            if "pipeline" in module or "blob" in msg.lower()[:120]:
                d["pipes"].append((t, level, module, msg))
    for w in d["windows"]:
        if w["dt"] is None or w["dt"] <= 0 or w["dt"] > 60:
            w["dt"] = w["n"] * w["median"] / 1e3
    return d


def parse_frames(run):
    p = os.path.join(run, "frames.csv")
    if not os.path.exists(p):
        return None
    rows = []
    with open(p) as f:
        for r in csv.DictReader(f):
            try:
                rows.append(dict(frame=int(r["frame"]), t=int(r["utc_us"]) / 1e6, ms=float(r["ms"]),
                                 pipe_wait=float(r["pipe_wait_ms"]), pipe_waits=int(r["pipe_waits"]),
                                 loaded=int(r["pipes_loaded"]), compiled=int(r["pipes_compiled"])))
            except (KeyError, ValueError):
                continue
    gp = os.path.join(run, "frames.csv.gpu.csv")
    if os.path.exists(gp):
        gpu = {}
        with open(gp) as f:
            for r in csv.DictReader(f):
                try:
                    gpu[int(r["frame"])] = (float(r["graphics_ms"]), float(r["compute_ms"]))
                except (KeyError, ValueError):
                    continue
        for r in rows:
            r["gpu"] = gpu.get(r["frame"])
    return rows


def shots(run):
    out = []
    p = os.path.join(run, "events.txt")
    if os.path.exists(p):
        for line in open(p):
            parts = line.split()
            if len(parts) >= 3 and parts[1] == "shot":
                took = next((float(x[5:]) for x in parts if x.startswith("took=")), 0.0)
                out.append((float(parts[0]), parts[2], took))
    return out


THROTTLE = {0x1: "idle", 0x2: "app clocks", 0x4: "sw power cap", 0x8: "hw slowdown", 0x10: "sync boost",
            0x20: "sw thermal", 0x40: "hw thermal", 0x80: "hw power brake", 0x100: "display clocks"}


def parse_gpu(run):
    """gpu-dmon.txt (nvidia-smi dmon -s pucm -o DT) and gpu-state.csv (pstate, clock event reasons, clocks,
    power) of the bench: one dict per second, by epoch second."""
    tz = 0
    tp = os.path.join(run, "gpu-tz.txt")
    if os.path.exists(tp):
        z = open(tp).read().strip().split("=")[-1]
        try:
            tz = (1 if z[0] == "+" else -1) * (int(z[1:3]) * 3600 + int(z[3:5]) * 60)
        except (ValueError, IndexError):
            tz = 0
    by = defaultdict(dict)
    dp = os.path.join(run, "gpu-dmon.txt")
    if os.path.exists(dp):
        cols = None
        for line in open(dp, errors="replace"):
            parts = line.split()
            if line.startswith("#Date"):
                cols = [parts[0][1:]] + parts[1:]
                continue
            if line.startswith("#") or not cols or len(parts) < len(cols):
                continue
            try:
                t = datetime.strptime(parts[0] + " " + parts[1], "%Y%m%d %H:%M:%S").replace(tzinfo=timezone.utc).timestamp() - tz
            except ValueError:
                continue
            row = dict(zip(cols, parts))
            for k_in, k_out in (("sm", "sm_pct"), ("mem", "mem_pct"), ("pwr", "power_w"), ("pclk", "sm_mhz"), ("mclk", "mem_mhz"),
                                ("gtemp", "temp_c")):
                try:
                    by[int(t)][k_out] = float(row[k_in])
                except (KeyError, ValueError):
                    pass
    sp = os.path.join(run, "gpu-state.csv")
    if os.path.exists(sp):
        for line in open(sp, errors="replace"):
            parts = [x.strip() for x in line.split(",")]
            if len(parts) < 3 or parts[0].startswith("timestamp"):
                continue
            try:
                t = datetime.strptime(parts[0], "%Y/%m/%d %H:%M:%S.%f").replace(tzinfo=timezone.utc).timestamp() - tz
            except ValueError:
                continue
            d = by[int(t)]
            d["pstate"] = parts[1]
            try:
                d["reasons"] = int(parts[2], 16)
            except ValueError:
                pass
            if len(parts) > 6:
                try:
                    d["power_limit_w"] = float(parts[6].split()[0])
                except (ValueError, IndexError):
                    pass
            if "sm_mhz" not in d and len(parts) > 3:
                try:
                    d["sm_mhz"] = float(parts[3].split()[0])
                    d["mem_mhz"] = float(parts[4].split()[0])
                    d["power_w"] = float(parts[5].split()[0])
                except (ValueError, IndexError):
                    pass
    return dict(by)


def gpu_means(gpu, lo, hi):
    secs = [v for t, v in gpu.items() if lo <= t < hi]
    if not secs:
        return None
    mean = lambda k: (sum(v[k] for v in secs if k in v) / max(1, sum(1 for v in secs if k in v))) if any(k in v for v in secs) else float("nan")
    pst = defaultdict(int)
    rs = defaultdict(int)
    for v in secs:
        if "pstate" in v:
            pst[v["pstate"]] += 1
        for bit, name in THROTTLE.items():
            if v.get("reasons", 0) & bit:
                rs[name] += 1
    n = len(secs)
    return dict(secs=n, sm_pct=mean("sm_pct"), mem_pct=mean("mem_pct"), sm_mhz=mean("sm_mhz"), mem_mhz=mean("mem_mhz"),
                power_w=mean("power_w"), power_limit_w=mean("power_limit_w"), temp_c=mean("temp_c"),
                pstate=", ".join(f"{k} {v * 100 // n}%" for k, v in sorted(pst.items(), key=lambda x: -x[1])),
                reasons=", ".join(f"{k} {v * 100 // n}%" for k, v in sorted(rs.items(), key=lambda x: -x[1])) or "none")


def load(run, spec=None):
    data = parse_log(os.path.join(run, "play.log"))
    if data["world"] is None:
        first = next((f["t"] for f in data["fps"] if f["draws"] >= ANCHOR_DRAWS), None)
        data["world"] = first
        data["world_marker"] = "first frame line of 500 draws or more (no `world starts` line)"
    else:
        data["world_marker"] = "`world starts`"
    if data["world"] is None:
        sys.exit(f"analyze.py: {run}: no world start in the log")
    # The frame line is the last second's: the first frame of 500 draws is within the second before it.
    anchor_line = next((f["t"] for f in data["fps"] if f["t"] >= data["world"] and f["draws"] >= ANCHOR_DRAWS), data["world"])
    data["anchor"] = max(data["world"], anchor_line - 1.0)
    data["frames"] = parse_frames(run)
    data["shots"] = shots(run)
    data["gpu"] = parse_gpu(run)
    if spec is None and os.path.exists(os.path.join(run, "scenes.txt")):
        spec = open(os.path.join(run, "scenes.txt")).read().strip()
    scenes = list(VICTORY_SCENES)
    if spec:
        scenes = []
        for part in spec.replace("\n", ",").split(","):
            if part.strip():
                name, rng = part.rsplit(":", 1)
                a, b = rng.split("-")
                scenes.append((name.strip(), float(a), float(b) if b else 1e9))
    lead = data["world"] - data["anchor"]
    data["scenes"] = ([("loading card", lead, 0)] if lead < 0 else []) + scenes
    data["name"] = os.path.basename(os.path.normpath(run))
    data["run"] = run
    return data


# ---------------------------------------------------------------- statistics


def pct(sorted_vals, q):
    if not sorted_vals:
        return float("nan")
    i = min(len(sorted_vals) - 1, max(0, math.ceil(q * len(sorted_vals)) - 1))
    return sorted_vals[i]


def scene_of(data, t):
    rel = t - data["anchor"]
    for name, a, b in data["scenes"]:
        if a <= rel < b:
            return name
    return "before world" if t < data["world"] else "-"


def frame_stats(rows):
    """From per-frame rows (each with ms)."""
    ms = sorted(r["ms"] for r in rows if r["ms"] > 0)
    if not ms:
        return None
    total = sum(ms)
    worst = max(rows, key=lambda r: r["ms"])
    p99, p999 = pct(ms, 0.99), pct(ms, 0.999)
    return dict(frames=len(ms), fps=len(ms) * 1e3 / total, low1=1e3 / p99, low01=1e3 / p999, median=pct(ms, 0.5),
                p95=pct(ms, 0.95), p99=p99, p999=p999, worst=worst["ms"], worst_t=worst["t"], worst_row=worst,
                c33=sum(v >= 33.4 for v in ms), c100=sum(v >= 100 for v in ms), c1000=sum(v >= 1000 for v in ms),
                pipe_wait=sum(r["pipe_wait"] for r in rows), compiled=sum(r["compiled"] for r in rows),
                gpu_gfx=(sum(r["gpu"][0] for r in rows if r.get("gpu")) / max(1, sum(1 for r in rows if r.get("gpu")))))


def window_stats(ws):
    """From the 5 s windows of the log (no frames.csv): lows are the windows' p99 (approximate)."""
    if not ws:
        return None
    frames = sum(w["n"] for w in ws)
    span = sum(w["dt"] for w in ws)
    p99 = sorted(w["p99"] for w in ws)
    worst = max(ws, key=lambda w: w["longest"])
    exact = all(w["exact"] for w in ws)
    c = (lambda k, th: sum(w[k] for w in ws)) if exact else (lambda k, th: sum(w["longest"] >= th for w in ws))
    med = sorted((w["median"], w["n"]) for w in ws)
    acc, median = 0, med[-1][0]
    for v, n in med:
        acc += n
        if acc >= frames / 2:
            median = v
            break
    return dict(frames=frames, fps=frames / span if span else float("nan"), low1=1e3 / max(w["p99"] for w in ws),
                low01=float("nan"), median=median, p95=sum(w["p95"] * w["n"] for w in ws) / frames, p99=p99[-1],
                p999=float("nan"), worst=worst["longest"], worst_t=worst["t"], worst_row=None,
                c33=c("c33", 33.4), c100=c("c100", 100), c1000=c("c1000", 1000), pipe_wait=float("nan"), compiled=0,
                gpu_gfx=float("nan"), approx=True)


def card_means(cards):
    if not cards:
        return None
    wsum = sum(num(c["frame"], "frames") or 1 for c in cards)
    w = lambda c: num(c["frame"], "frames") or 1
    mean = lambda get: sum(get(c) * w(c) for c in cards) / wsum
    out = dict(frame={k: mean(lambda c, k=k: num(c["frame"], k)) for k in
                      ("frame_ms", "graphics_busy_ms", "graphics_idle_ms", "compute_busy_ms", "compute_idle_ms")})
    keys = set().union(*(c["phases"].keys() for c in cards))
    out["phases"] = sorted(((k, mean(lambda c, k=k: c["phases"].get(k, 0.0))) for k in keys), key=lambda x: -x[1])
    ck = set().union(*(c["cpu"].keys() for c in cards))
    out["cpu"] = {k: mean(lambda c, k=k: c["cpu"].get(k, 0.0)) for k in sorted(ck)}
    pk = [k for k in ("wait_ms", "waits", "loaded", "compiled") if any(k in c["pipe"] for c in cards)]
    out["pipe"] = {k: mean(lambda c, k=k: c["pipe"].get(k, 0.0)) for k in pk}
    out["pipe_wait_total_ms"] = sum(c["pipe"].get("wait_ms_total", 0.0) for c in cards)
    out["compiled_total"] = sum(c["pipe"].get("compiled_total", 0.0) for c in cards)
    return out


def summarize(data):
    """Per scene and whole run (from the anchor)."""
    rows = []
    a0 = data["anchor"]
    spans = [(n, a, b) for n, a, b in data["scenes"]] + [("whole run", 0, 1e9)]
    for name, a, b in spans:
        lo, hi = a0 + a, a0 + b
        if data["frames"]:
            st = frame_stats([r for r in data["frames"] if lo <= r["t"] < hi])
        else:
            st = window_stats([w for w in data["windows"] if lo <= w["t"] - w["dt"] / 2 < hi])
        cs = [c for c in data["cards"] if lo <= c["t"] < hi]
        fl = [f for f in data["fps"] if lo <= f["t"] < hi]
        ws = [w for w in data["worsts"] if lo <= w["t"] < hi]
        r = dict(name=name, a=a, b=b, st=st, card=card_means(cs), gpu=gpu_means(data["gpu"], lo, hi) if data["gpu"] else None,
                 draws=sum(f["draws"] for f in fl) / len(fl) if fl else float("nan"),
                 worst_card=max(ws, key=lambda w: w.get("frame_ms", 0)) if ws else None)
        if st and data["frames"] is not None:
            last = max((x["t"] for x in data["frames"] if lo <= x["t"] < hi), default=lo)
            r["b_seen"] = last - a0
        rows.append(r)
    return rows


# ---------------------------------------------------------------- output


def f1(v, nd=1):
    return "-" if v is None or (isinstance(v, float) and math.isnan(v)) else f"{v:.{nd}f}"


def graph(data, out):
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    a0 = data["anchor"]
    fig, ax = plt.subplots(4, 1, figsize=(15, 12), sharex=True)
    if data["frames"]:
        fr = [r for r in data["frames"] if r["t"] >= data["world"] - 30]
        x = [r["t"] - a0 for r in fr]
        ax[0].plot(x, [1e3 / r["ms"] if r["ms"] > 0 else 0 for r in fr], color="#2a6fdb", lw=0.3, alpha=0.5, label="per frame")
        # 1 s rolling fps
        sec = defaultdict(list)
        for r in fr:
            sec[int(r["t"] - a0)].append(r["ms"])
        xs = sorted(sec)
        ax[0].plot(xs, [len(sec[s]) * 1e3 / sum(sec[s]) for s in xs], color="#1b3d7a", lw=1.2, label="1 s average")
        ax[1].plot(x, [r["ms"] for r in fr], color="#2a6fdb", lw=0.4, label="frame ms")
        if any(r.get("gpu") for r in fr):
            g = [(r["t"] - a0, r["gpu"][0]) for r in fr if r.get("gpu")]
            ax[1].plot([p[0] for p in g], [p[1] for p in g], color="#009e73", lw=0.4, alpha=0.7, label="graphics queue busy ms")
        ax[2].semilogy(x, [max(r["ms"], 1) for r in fr], color="#b2182b", lw=0.4, label="frame ms (log)")
        pw = [(r["t"] - a0, r["pipe_wait"]) for r in fr if r["pipe_wait"] > 0]
        if pw:
            ax[2].scatter([p[0] for p in pw], [max(p[1], 1) for p in pw], s=8, color="#e69f00", label="pipeline wait ms", zorder=3)
    else:
        ws = data["windows"]
        x = [w["t"] - a0 for w in ws]
        ax[0].plot(x, [w["n"] / w["dt"] if w["dt"] else 0 for w in ws], color="#2a6fdb", label="fps (5 s window)")
        ax[1].plot(x, [w["median"] for w in ws], label="median", color="#2a6fdb")
        ax[1].plot(x, [w["p95"] for w in ws], label="p95", color="#e69f00")
        ax[1].plot(x, [w["p99"] for w in ws], label="p99", color="#d55e00")
        ax[2].semilogy(x, [max(w["longest"], 1) for w in ws], ".-", color="#b2182b", label="longest frame")
    ax[0].axhline(60, color="#999", lw=0.6, ls="--")
    ax[0].set_ylim(0, 75)
    ax[0].set_ylabel("fps")
    ax[0].legend(loc="upper right", fontsize=8)
    for y in (16.7, 33.4):
        ax[1].axhline(y, color="#999", lw=0.6, ls=":")
    ax[1].set_ylim(0, 100)
    ax[1].set_ylabel("ms")
    ax[1].legend(loc="upper right", fontsize=8)
    for y in (33.4, 100, 1000):
        ax[2].axhline(y, color="#999", lw=0.6, ls=":")
    ax[2].set_ylabel("ms (log)")
    ax[2].legend(loc="upper right", fontsize=8)
    cs = data["cards"]
    if cs:
        cx = [c["t"] - a0 for c in cs]
        ax[3].plot(cx, [num(c["frame"], "frame_ms") for c in cs], label="frame ms (card window)", color="#333")
        ax[3].plot(cx, [num(c["frame"], "graphics_busy_ms") for c in cs], label="graphics queue busy ms", color="#009e73")
        ax[3].plot(cx, [num(c["frame"], "compute_busy_ms") for c in cs], label="compute queue busy ms", color="#cc79a7")
        ax[3].plot(cx, [c["cpu"].get("larp_card_wait_ms", 0) for c in cs], label="larp card wait ms", color="#56b4e9")
        ax[3].plot(cx, [c["cpu"].get("title_execute_ms", 0) for c in cs], label="title execute ms", color="#e69f00")
        ax[3].legend(loc="upper right", fontsize=8)
    ax[3].set_ylim(0, 60)
    ax[3].set_ylabel("ms / frame")
    ax[3].set_xlabel("seconds since anchor (first 500-draw frame)")
    end = (max(r["t"] for r in data["frames"]) if data["frames"] else max(w["t"] for w in data["windows"])) - a0
    colors = ["#f0f0f0", "#dde8f5"]
    for a in ax:
        for i, (name, s, e) in enumerate(data["scenes"]):
            a.axvspan(s, min(e, end), color=colors[i % 2], zorder=0)
        for st, _, _ in data["shots"]:
            a.axvline(st - a0, color="#bbb", lw=0.4, zorder=0)
        a.set_xlim(data["world"] - a0 - 5, end)
    for name, s, e in data["scenes"]:
        ax[0].text((s + min(e, end)) / 2, 1.01, name, transform=ax[0].get_xaxis_transform(), ha="center", fontsize=8)
    fig.suptitle(data["name"])
    fig.tight_layout()
    fig.savefig(out, dpi=90)
    plt.close(fig)


def contact(items, out, cols=3, title=""):
    """items: [(label, path)] -> a grid image, `cols` per row (matplotlib, no imagemagick)."""
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    import matplotlib.image as mpimg

    if not items:
        return False
    rows = math.ceil(len(items) / cols)
    fig, axes = plt.subplots(rows, cols, figsize=(8 * cols, 2.6 * rows), squeeze=False)
    for i in range(rows * cols):
        a = axes[i // cols][i % cols]
        a.axis("off")
        if i < len(items):
            label, p = items[i]
            if p and os.path.exists(p):
                a.imshow(mpimg.imread(p))
            a.set_title(label, fontsize=10)
    if title:
        fig.suptitle(title, fontsize=12)
    fig.tight_layout()
    fig.savefig(out, dpi=80)
    plt.close(fig)
    return True


def world_shots(run):
    d = os.path.join(run, "shots")
    if not os.path.isdir(d):
        return {}
    return {f[:-4]: os.path.join(d, f) for f in sorted(os.listdir(d)) if f.endswith(".jpg") and not f.startswith("pre-")}


def stats_table(rows, L):
    approx = any(r["st"] and r["st"].get("approx") for r in rows)
    L += ["| scene | s (anchor) | frames | avg fps | 1% low | 0.1% low | median | p95 | p99 | worst ms | worst at | ≥33.4 | ≥100 | ≥1000 | pipe wait ms | draws/f |",
          "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for r in rows:
        st = r["st"]
        rng = f"{r['a']:.0f}-" + ("" if r["b"] >= 1e8 else f"{r['b']:.0f}")
        if not st:
            L.append(f"| {r['name']} | {rng} | 0 |" + " |" * 13)
            continue
        L.append(f"| {r['name']} | {rng} | {st['frames']} | {f1(st['fps'])} | {f1(st['low1'])} | {f1(st['low01'])} | {f1(st['median'])} | "
                 f"{f1(st['p95'])} | {f1(st['p99'])} | {f1(st['worst'], 0)} | {utc(st['worst_t'])} | {st['c33']} | {st['c100']} | "
                 f"{st['c1000']} | {f1(st['pipe_wait'], 0)} | {f1(r['draws'], 0)} |")
    if approx:
        L.append("\n(No frames.csv: from the log's 5 s windows; 1% low = 1000 / worst window p99, no 0.1% low; the ≥ counts are "
                 "frames where the build logs them, else windows.)")


def report(run, spec=None):
    data = load(run, spec)
    rows = summarize(data)
    a0 = data["anchor"]
    L = [f"# Bench run {data['name']}", ""]
    envp = os.path.join(run, "env.txt")
    if os.path.exists(envp):
        L += ["```", *[l.rstrip() for l in open(envp)][:5], "```", ""]
    L += [f"- World start: {data['world_marker']} at {utc(data['world'])} UTC; anchor (first frame of {ANCHOR_DRAWS}+ draws) "
          f"{a0 - data['world']:+.1f} s after it. Scene times below are seconds since the anchor.",
          f"- Per-frame data: {'frames.csv (' + str(len(data['frames'])) + ' presents)' if data['frames'] else 'none (5 s windows)'}; "
          f"1% / 0.1% low = fps at the 99th / 99.9th percentile frame time."]
    if data["prewarm"]:
        L.append(f"- Prewarm (menu hold) ended at {utc(data['prewarm'][0])}: `{data['prewarm'][1][:330]}`")
    L += ["", "## Frame times", ""]
    stats_table(rows, L)
    whole = rows[-1]
    st = whole["st"]
    if st:
        wr = st.get("worst_row") or {}
        L += ["", f"**Worst frame of the run:** {st['worst']:.1f} ms at {utc(st['worst_t'])} UTC "
              f"({st['worst_t'] - a0:+.1f} s, {scene_of(data, st['worst_t'])})"
              + (f"; title threads waited {wr.get('pipe_wait', 0):.1f} ms for pipelines in it ({wr.get('pipe_waits', 0)} waits), "
                 f"{wr.get('compiled', 0)} pipelines compiled, {wr.get('loaded', 0)} loaded"
                 + (f"; graphics queue busy {wr['gpu'][0]:.1f} ms" if wr.get("gpu") else "") if wr else "") + "."]
    # The card's state (nvidia-smi).
    L += ["", "## The card's state (nvidia-smi, once a second)", ""]
    if data["gpu"]:
        L += ["| scene | s | SM % | mem % | SM MHz | mem MHz | power W (limit) | temp C | pstate | clock event reasons (share of seconds) |",
              "|---|---|---|---|---|---|---|---|---|---|"]
        pre = gpu_means(data["gpu"], data["world"] - 120, data["world"])
        for r in ([dict(name="2 min before world", gpu=pre)] if pre else []) + rows:
            g = r["gpu"]
            if g:
                L.append(f"| {r['name']} | {g['secs']} | {f1(g['sm_pct'], 0)} | {f1(g['mem_pct'], 0)} | {f1(g['sm_mhz'], 0)} | "
                         f"{f1(g['mem_mhz'], 0)} | {f1(g['power_w'], 0)} ({f1(g['power_limit_w'], 0)}) | {f1(g['temp_c'], 0)} | "
                         f"{g['pstate']} | {g['reasons']} |")
    else:
        L.append("No gpu-dmon.txt / gpu-state.csv (a bench before the nvidia-smi monitors, or GPU_MON=0).")
    # Average frame breakdown.
    L += ["", "## The average frame (LARP_CARD_TIMES)", ""]
    cost = [c for c in data["card_cost"] if data["world"] is None or c["t"] >= data["world"]]
    if cost:
        modes = sorted({c["mode"] for c in cost})
        st = sorted(c["stamps"] for c in cost if c["stamps"] is not None)
        rb = sorted(c["resolves"] for c in cost if c["resolves"] is not None)
        line = f"Mode LARP_CARD_TIMES={'/'.join(modes)}"
        if st:
            line += f"; per frame (median of the 5 s windows): {st[len(st) // 2]:.0f} timestamps, {rb[len(rb) // 2]:.1f} read-backs"
        L += [line + (" (=1 costs ~12 ms/frame of its own: compare frame times only between runs of one mode)."
                      if "1" in modes else "."), ""]
    if any(r["card"] for r in rows):
        L += ["| scene | frame ms | gfx busy | gfx idle | compute busy | GPU-bound? | larp card wait | title execute | larp prep | pipe wait ms/f | compiled/f |",
              "|---|---|---|---|---|---|---|---|---|---|---|"]
        for r in rows:
            c = r["card"]
            if not c:
                continue
            cf, cpu, pp = c["frame"], c["cpu"], c["pipe"]
            share = cf["graphics_busy_ms"] / cf["frame_ms"] if cf["frame_ms"] else 0
            L.append(f"| {r['name']} | {cf['frame_ms']:.2f} | {cf['graphics_busy_ms']:.2f} | {cf['graphics_idle_ms']:.2f} | "
                     f"{cf['compute_busy_ms']:.2f} | gfx {share * 100:.0f}% | {cpu.get('larp_card_wait_ms', 0):.2f} | "
                     f"{cpu.get('title_execute_ms', 0):.2f} | {cpu.get('larp_prep_ms', 0):.2f} | {f1(pp.get('wait_ms'), 2)} | "
                     f"{f1(pp.get('compiled'), 2)} |")
        ck = sorted(set().union(*(r["card"]["cpu"].keys() for r in rows if r["card"])))
        L += ["", "### card cpu (ms per frame)", "", "| scene | " + " | ".join(k.replace("_ms", "") for k in ck) + " |",
              "|---" * (len(ck) + 1) + "|"]
        for r in rows:
            if r["card"]:
                L.append(f"| {r['name']} | " + " | ".join(f"{r['card']['cpu'].get(k, 0):.2f}" for k in ck) + " |")
        for r in rows:
            if r["card"]:
                L += ["", f"### Phases, average frame: {r['name']} (top 15, ms/frame)", "", "| queue | phase | ms |", "|---|---|---|"]
                L += [f"| {q} | {n} | {ms:.3f} |" for (q, n), ms in r["card"]["phases"][:15]]
    else:
        L.append("No `card` rows (run without LARP_CARD_TIMES=phases or =1).")
    # Worst frame breakdown.
    L += ["", "## The worst frame (card worst rows: the slowest present of each 5 s window)", ""]
    ws = [w for w in data["worsts"] if w["t"] >= data["world"]]
    if ws:
        L += ["| scene | worst frame ms | at | gfx busy | compute busy | pipeline wait ms (waits) | top phases (ms) |", "|---|---|---|---|---|---|---|"]
        for r in rows:
            w = r["worst_card"]
            if not w:
                continue
            top = "; ".join(f"{n} {ms:.1f}" for q, n, ms in w["phases"][:4])
            L.append(f"| {r['name']} | {w.get('frame_ms', 0):.1f} | {utc(w['t'])} | {w.get('graphics_busy_ms', 0):.1f} | "
                     f"{w.get('compute_busy_ms', 0):.1f} | {w.get('pipe_wait_ms', 0):.1f} ({w.get('pipe_waits', 0):.0f}) | {top} |")
        w = max(ws, key=lambda w: w.get("frame_ms", 0))
        busy = w.get("graphics_busy_ms", 0)
        why = ("a pipeline build hitch (title threads waited for pipelines)" if w.get("pipe_wait_ms", 0) >= 0.5 * w.get("frame_ms", 1)
               else "GPU-bound (the card's work that landed in it fills it)" if busy >= 0.8 * w.get("frame_ms", 1)
               else "CPU/other side (the card idle most of it; no pipeline wait)")
        L += ["", f"**Worst of the run:** {w.get('frame_ms', 0):.1f} ms (frame {w.get('frame', 0):.0f}, window ending {utc(w['t'])}, "
              f"{scene_of(data, w['t'])}): graphics busy {busy:.1f} ms, compute {w.get('compute_busy_ms', 0):.1f} ms, title threads' "
              f"pipeline waits {w.get('pipe_wait_ms', 0):.1f} ms in {w.get('pipe_waits', 0):.0f}; reading: {why}.", "",
              "| queue | phase | ms |", "|---|---|---|"]
        L += [f"| {q} | {n} | {ms:.2f} |" for q, n, ms in w["phases"]]
    else:
        L.append("No `card worst` rows (a larp build before them, or LARP_CARD_TIMES off).")
    # Hitches.
    L += ["", "## Hitches (frames of 100 ms or more)", ""]
    shot_list = data["shots"]
    if data["frames"]:
        hs = [r for r in data["frames"] if r["ms"] >= 100]
        L += ["| t (s) | UTC | scene | ms | pipeline wait ms | compiled | gfx busy | shot near |", "|---|---|---|---|---|---|---|---|"]
        for r in hs[:100]:
            near = [s for s in shot_list if r["t"] - r["ms"] / 1e3 - 0.3 <= s[0] <= r["t"] + 0.3]
            L.append(f"| {r['t'] - a0:.1f} | {utc(r['t'])} | {scene_of(data, r['t'])} | {r['ms']:.0f} | {r['pipe_wait']:.0f} | "
                     f"{r['compiled']} | {f1(r['gpu'][0]) if r.get('gpu') else '-'} | {', '.join(s[1] for s in near)} |")
        L += ["", f"{len(hs)} frames of 100 ms or more" + (" (first 100 listed)" if len(hs) > 100 else "") + "."]
    else:
        L += ["| t (s) | scene | frames ≥100 | longest | the long ones (ms) | shot in window |", "|---|---|---|---|---|---|"]
        n = 0
        for w in data["windows"]:
            if w["longest"] < 100:
                continue
            n += 1
            near = [s for s in shot_list if w["t"] - w["dt"] - 0.5 <= s[0] <= w["t"] + 0.5]
            L.append(f"| {w['t'] - a0:.0f} | {scene_of(data, w['t'] - w['dt'] / 2)} | {w['c100'] if w['exact'] else '?'} | "
                     f"{w['longest']:.0f} | {', '.join(f'{v:.0f}' for v in w['longs'])} | {', '.join(s[1] for s in near)} |")
        L += ["", f"{n} windows with a hitch."]
    # Pipelines.
    L += ["", "## Pipelines and blobs", ""]
    by, after = defaultdict(int), defaultdict(int)
    for t, lvl, mod, msg in data["pipes"]:
        key = f"{lvl} {mod}: {re.sub(r'[0-9]+', 'N', msg)[:90]}"
        by[key] += 1
        after[key] += t >= data["world"]
    made = [f for f in data["fps"] if f["t"] >= data["world"] and f["being_made"]]
    tot = whole["card"]
    L += [f"- frame lines after world start with pipelines being made: {len(made)}; dropped draws: {sum(f['dropped'] for f in data['fps'])}"]
    if tot:
        L.append(f"- from the anchor: title threads waited {tot['pipe_wait_total_ms']:.0f} ms for pipelines; {tot['compiled_total']:.0f} compiled")
    L += ["", "| lines | after world | kind |", "|---|---|---|"]
    L += [f"| {n} | {after[k]} | `{k}` |" for k, n in sorted(by.items(), key=lambda x: -x[1])[:25]]
    shots_map = world_shots(run)
    if shots_map:
        names = sorted(shots_map)
        contact([(f"{int(n)} s since world start ({scene_of(data, data['world'] + int(n))})", shots_map[n]) for n in names],
                os.path.join(run, "contact.jpg"), 3, data["name"])
    stale = []
    if shots_map:
        import hashlib
        names = sorted(shots_map)
        sums = [hashlib.md5(open(shots_map[n], "rb").read()).hexdigest() for n in names]
        stale = [names[i] for i in range(1, len(names)) if sums[i] == sums[i - 1]]
    L += ["", f"Screenshots: {len(data['shots'])} (shots/, named by seconds since `world starts`); contact.jpg; graph.png."
          + (f" STALE (byte-identical to the shot before: the window grab got an old frame, e.g. the monitor asleep): "
             f"{', '.join(stale)}." if stale else ""), ""]
    with open(os.path.join(run, "report.md"), "w") as f:
        f.write("\n".join(L))
    graph(data, os.path.join(run, "graph.png"))
    print(os.path.join(run, "report.md"))
    return data, rows


# ---------------------------------------------------------------- compare


def compare(run_a, run_b, out=None):
    da, db = load(run_a), load(run_b)
    ra, rb = summarize(da), summarize(db)
    out = out or os.path.join(run_b, f"compare-{da['name']}")
    os.makedirs(out, exist_ok=True)
    A, B = da["name"], db["name"]
    L = [f"# {B} vs {A}", "", f"Deltas are {B} minus {A}. fps: higher is better; ms: lower is better.", "",
         "| scene | avg fps A | B | Δ | 1% low A | B | Δ | 0.1% low A | B | Δ | worst ms A | B | ≥100 A | B | gfx busy ms A | B |",
         "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    bymame = {r["name"]: r for r in rb}
    clocks = []
    for r in ra:
        s = bymame.get(r["name"])
        if not s or not r["st"] or not s["st"]:
            continue
        x, y = r["st"], s["st"]
        gb = lambda q: q["card"]["frame"]["graphics_busy_ms"] if q["card"] else float("nan")
        ga, gb2 = r.get("gpu"), s.get("gpu")
        if ga and gb2:
            clocks.append(f"| {r['name']} | {f1(ga['sm_mhz'], 0)} | {f1(gb2['sm_mhz'], 0)} | {f1(ga['power_w'], 0)} | {f1(gb2['power_w'], 0)} | "
                          f"{f1(ga['sm_pct'], 0)} | {f1(gb2['sm_pct'], 0)} | {ga['pstate']} | {gb2['pstate']} |")
        L.append(f"| {r['name']} | {f1(x['fps'])} | {f1(y['fps'])} | {f1(y['fps'] - x['fps'])} | {f1(x['low1'])} | {f1(y['low1'])} | "
                 f"{f1(y['low1'] - x['low1'])} | {f1(x['low01'])} | {f1(y['low01'])} | {f1(y['low01'] - x['low01'])} | "
                 f"{f1(x['worst'], 0)} | {f1(y['worst'], 0)} | {x['c100']} | {y['c100']} | {f1(gb(r), 2)} | {f1(gb(s), 2)} |")
    if clocks:
        L += ["", f"| scene | SM MHz {A} | {B} | power W {A} | {B} | SM % {A} | {B} | pstate {A} | {B} |", "|---|---|---|---|---|---|---|---|---|", *clocks]
    # Phase deltas per scene, the largest moves.
    for r in ra:
        s = bymame.get(r["name"])
        if not s or not r["card"] or not s["card"]:
            continue
        pa, pb = dict(r["card"]["phases"]), dict(s["card"]["phases"])
        keys = set(pa) | set(pb)
        moves = sorted(((k, pa.get(k, 0.0), pb.get(k, 0.0)) for k in keys), key=lambda m: -abs(m[2] - m[1]))[:10]
        L += ["", f"### Phases: {r['name']} (largest moves, ms/frame)", "", f"| queue | phase | {A} | {B} | Δ |", "|---|---|---|---|---|"]
        L += [f"| {q} | {n} | {a:.3f} | {b:.3f} | {b - a:+.3f} |" for (q, n), a, b in moves]
        ca, cb = r["card"]["cpu"], s["card"]["cpu"]
        L += ["", "| card cpu | " + A + " | " + B + " | Δ |", "|---|---|---|---|"]
        L += [f"| {k} | {ca.get(k, 0):.2f} | {cb.get(k, 0):.2f} | {cb.get(k, 0) - ca.get(k, 0):+.2f} |" for k in sorted(set(ca) | set(cb))]
    sa, sb = world_shots(run_a), world_shots(run_b)
    common = sorted(set(sa) & set(sb))
    if common:
        pairs = []
        for n in common:
            pairs += [(f"{int(n)} s: {A}", sa[n]), (f"{int(n)} s: {B}", sb[n])]
        contact(pairs, os.path.join(out, "side-by-side.jpg"), 2, f"{A} (left) vs {B} (right), seconds since world start")
        L += ["", f"side-by-side.jpg: {len(common)} matched screenshots (same seconds since `world starts`; the anchors differ by "
              f"{(db['anchor'] - db['world']) - (da['anchor'] - da['world']):+.1f} s)."]
    with open(os.path.join(out, "compare.md"), "w") as f:
        f.write("\n".join(L) + "\n")
    print(os.path.join(out, "compare.md"))


def main():
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)
    if args[0] == "--compare":
        if len(args) < 3:
            sys.exit(__doc__)
        compare(args[1], args[2], args[3] if len(args) > 3 else None)
        return
    spec = args[args.index("--scenes") + 1] if "--scenes" in args else None
    report(args[0], spec)


if __name__ == "__main__":
    main()
