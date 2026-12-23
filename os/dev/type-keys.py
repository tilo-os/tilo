#!/usr/bin/env python3
"""Type one line on a QEMU keyboard. Neither arguments nor errors include the text."""

import json
import socket
import sys
import time


# US physical keyboard, QEMU QKeyCode names in unshifted order.
PLAIN = "1234567890-=[]\\;',./` "
SHIFTED = "!@#$%^&*()_+{}|:\"<>?~"
CODES = (
    "1 2 3 4 5 6 7 8 9 0 minus equal bracket_left bracket_right backslash "
    "semicolon apostrophe comma dot slash grave_accent spc"
).split()
KEYS = dict(zip(PLAIN, CODES, strict=True))
KEYS.update(zip(SHIFTED, CODES[:-1], strict=True))


def stroke(char):
    if char.isascii() and char.isalpha():
        code = char.lower()
    elif char in KEYS:
        code = KEYS[char]
    else:
        raise SystemExit("vm type: unsupported character")
    keys = ["shift", code] if char.isupper() or char in SHIFTED else [code]
    return [{"type": "qcode", "data": key} for key in keys]


def execute(stream, name, **arguments):
    stream.write(json.dumps({"execute": name, "arguments": arguments}).encode() + b"\n")
    stream.flush()
    while line := stream.readline():
        reply = json.loads(line)
        if "return" in reply:
            return
        if "event" not in reply:
            raise SystemExit(f"vm type: QEMU rejected {name}")
    raise SystemExit("vm type: QEMU closed the monitor")


def main():
    strokes = [stroke(c) for c in sys.stdin.read().removesuffix("\n")]
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(15)
        sock.connect(sys.argv[1])
        with sock.makefile("rwb") as stream:
            if "QMP" not in json.loads(stream.readline()):
                raise SystemExit("vm type: expected a QMP greeting")
            execute(stream, "qmp_capabilities")
            for keys in strokes:
                # The guest keyboard needs distinct press and release reports.
                # Match vm.sh cmd_keys. QMP acknowledges enqueueing the key,
                # not its delivery to the focused guest app.
                execute(stream, "send-key", keys=keys, **{"hold-time": 20})
                time.sleep(0.12)


if __name__ == "__main__":
    main()
