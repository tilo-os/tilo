#!/usr/bin/env python3
"""A game controller plugged into this box, as udev sees one: a uinput pad with the face buttons
and two sticks, whose south button a hand presses and releases five times a second until the box
stops it. Runs as root (/dev/uinput). The kernel's input_id builtin classifies it as a joystick, as
it does a USB pad.

    pad.py NAME
"""

import fcntl
import os
import struct
import sys
import time

EV_SYN, EV_KEY, EV_ABS = 0, 1, 3
BTN_SOUTH, BTN_EAST, BTN_NORTH, BTN_WEST = 0x130, 0x131, 0x133, 0x134
BTN_SELECT, BTN_START, BTN_MODE = 0x13A, 0x13B, 0x13C
ABS_X, ABS_Y, ABS_RX, ABS_RY = 0, 1, 3, 4
BUS_USB = 0x03


def _ioc(direction: int, number: int, size: int) -> int:
    return (direction << 30) | (size << 16) | (ord("U") << 8) | number


UI_DEV_CREATE = _ioc(0, 1, 0)
UI_DEV_SETUP = _ioc(1, 3, 92)
UI_ABS_SETUP = _ioc(1, 4, 28)
UI_SET_EVBIT = _ioc(1, 100, 4)
UI_SET_KEYBIT = _ioc(1, 101, 4)
UI_SET_ABSBIT = _ioc(1, 103, 4)


def emit(fd: int, kind: int, code: int, value: int) -> None:
    now = time.time()
    os.write(fd, struct.pack("llHHi", int(now), int((now % 1) * 1e6), kind, code, value))


def main() -> int:
    name = (sys.argv[1] if len(sys.argv) > 1 else "E2E Pad").encode()[:79]
    fd = os.open("/dev/uinput", os.O_WRONLY | os.O_NONBLOCK)
    for kind in (EV_KEY, EV_ABS):
        fcntl.ioctl(fd, UI_SET_EVBIT, kind)
    for button in (BTN_SOUTH, BTN_EAST, BTN_NORTH, BTN_WEST, BTN_SELECT, BTN_START, BTN_MODE):
        fcntl.ioctl(fd, UI_SET_KEYBIT, button)
    for axis in (ABS_X, ABS_Y, ABS_RX, ABS_RY):
        fcntl.ioctl(fd, UI_SET_ABSBIT, axis)
        # code, then input_absinfo: value, minimum, maximum, fuzz, flat, resolution.
        fcntl.ioctl(fd, UI_ABS_SETUP, struct.pack("HxxiiiiiI", axis, 0, -32768, 32767, 16, 128, 0))
    # A pid.codes test id: no real controller's, and not the forwarded pad's.
    setup = struct.pack("HHHH80sI", BUS_USB, 0x1209, 0x0E2E, 1, name, 0)
    fcntl.ioctl(fd, UI_DEV_SETUP, setup)
    fcntl.ioctl(fd, UI_DEV_CREATE)
    print("plugged in", flush=True)
    pressed = 0
    while True:
        pressed ^= 1
        emit(fd, EV_KEY, BTN_SOUTH, pressed)
        emit(fd, EV_ABS, ABS_X, 12000 if pressed else 0)
        emit(fd, EV_SYN, 0, 0)
        time.sleep(0.1)


if __name__ == "__main__":
    sys.exit(main())
