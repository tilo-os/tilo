#!/usr/bin/env python3
"""What one of this box's devices gave within a few seconds, as JSON on one line.

    heard.py pad NAME SECONDS        the input device called NAME: its node and the button and
                                     axis events read from it (root)
    heard.py sound FILE              raw s16 mono sound: its samples and their loudness (RMS)
    heard.py frame FILE WIDTH HEIGHT one raw GRAY8 frame: its size and how much its pixels vary
"""

import json
import math
import os
import select
import struct
import sys
import time


def pad(name: str, seconds: float) -> dict:
    node = None
    for entry in sorted(os.listdir("/sys/class/input")):
        if not entry.startswith("event"):
            continue
        try:
            with open(f"/sys/class/input/{entry}/device/name") as f:
                if f.read().strip() == name:
                    node = f"/dev/input/{entry}"
        except OSError:
            continue
    if node is None:
        return {"node": None, "buttons": 0, "axes": 0}
    fd = os.open(node, os.O_RDONLY | os.O_NONBLOCK)
    buttons = axes = 0
    deadline = time.monotonic() + seconds
    size = struct.calcsize("llHHi")
    while (left := deadline - time.monotonic()) > 0:
        if not select.select([fd], [], [], left)[0]:
            continue
        try:
            data = os.read(fd, size * 64)
        except BlockingIOError:
            continue
        for offset in range(0, len(data) - size + 1, size):
            _, _, kind, _, _ = struct.unpack_from("llHHi", data, offset)
            buttons += kind == 1
            axes += kind == 3
    os.close(fd)
    return {"node": node, "buttons": buttons, "axes": axes}


def sound(path: str) -> dict:
    data = open(path, "rb").read()
    count = len(data) // 2
    samples = struct.unpack(f"<{count}h", data[: count * 2]) if count else ()
    rms = math.sqrt(sum(s * s for s in samples) / count) if count else 0.0
    return {"samples": count, "rms": round(rms, 1)}


def frame(path: str, width: int, height: int) -> dict:
    data = open(path, "rb").read()
    pixels = data[: width * height]
    if not pixels:
        return {"bytes": len(data), "distinct": 0, "spread": 0}
    return {"bytes": len(data), "distinct": len(set(pixels)), "spread": max(pixels) - min(pixels)}


def main() -> int:
    what = sys.argv[1]
    if what == "pad":
        said = pad(sys.argv[2], float(sys.argv[3]))
    elif what == "sound":
        said = sound(sys.argv[2])
    else:
        said = frame(sys.argv[2], int(sys.argv[3]), int(sys.argv[4]))
    print(json.dumps(said), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
