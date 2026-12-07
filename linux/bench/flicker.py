#!/usr/bin/env python3
"""Flicker check for a bench burst (gtapc-bench.sh bursts/<s>.mkv, lossless, 60 fps grab).

Counts, per 128-px column band of the full-resolution frame, pixels that flip A→B→A over three
consecutive *distinct* frames (a change of more than CHANGE grey levels, then back within REVERT):
steady motion and camera pans do not come back, a flickering pass does. Prints the bands with
counts and the share right of x=4096 (the 32:9 seam of 8-bit tile x on 16-px tiles).

    python3 -I linux/bench/flicker.py runs/NAME/bursts/0330.mkv [more.mkv ...]
"""
import subprocess, sys, json
import numpy as np

CHANGE, REVERT, BAND = 20, 8, 128


def frames(path):
    info = json.loads(subprocess.run(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
                                      "stream=width,height", "-of", "json", path],
                                     capture_output=True, check=True).stdout)["streams"][0]
    w, h = info["width"], info["height"]
    p = subprocess.Popen(["ffmpeg", "-v", "error", "-i", path, "-f", "rawvideo", "-pix_fmt", "gray", "-"],
                         stdout=subprocess.PIPE)
    prev = None
    while True:
        buf = p.stdout.read(w * h)
        if len(buf) < w * h:
            break
        f = np.frombuffer(buf, np.uint8).reshape(h, w).astype(np.int16)
        if prev is not None and np.array_equal(f, prev):
            continue  # a repeated present: the grab is faster than the game
        prev = f
        yield f
    p.wait()


def check(path):
    fs = list(frames(path))
    if len(fs) < 3:
        print(f"{path}: {len(fs)} distinct frames, too few"); return
    w = fs[0].shape[1]
    counts = np.zeros(w, np.int64)
    for a, b, c in zip(fs, fs[1:], fs[2:]):
        flip = (np.abs(b - a) > CHANGE) & (np.abs(c - a) < REVERT)
        counts += flip.sum(0)
    bands = counts[: w // BAND * BAND].reshape(-1, BAND).sum(1)
    total = int(bands.sum())
    right = int(counts[4096:].sum()) if w > 4096 else 0
    print(f"{path}: {len(fs)} distinct frames, {w}x{fs[0].shape[0]}, flicker pixels {total}"
          + (f", right of 4096: {right} ({100 * right / max(total, 1):.0f} %)" if w > 4096 else ""))
    for i, n in enumerate(bands):
        if n > max(20, total * 0.02):
            print(f"  x {i * BAND:5d}-{(i + 1) * BAND - 1:5d}: {int(n)}")


for p in sys.argv[1:]:
    check(p)
