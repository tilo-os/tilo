#!/usr/bin/env python3
"""A 440 Hz tone, raw s16 mono at 48 kHz, on standard output until it is stopped: what a voice
into this box's microphone stands for."""

import math
import struct
import sys

RATE, PITCH, LOUD = 48_000, 440, 12_000
period = [int(LOUD * math.sin(2 * math.pi * PITCH * n / RATE)) for n in range(RATE // 40)]
chunk = struct.pack(f"<{len(period)}h", *period)
out = sys.stdout.buffer
while True:
    out.write(chunk)
    out.flush()
