#!/usr/bin/env python3
"""Deterministic PTY app for the private drawer. Log only SGR mouse reports."""
import os
import re
import tty
from pathlib import Path

tty.setraw(0)
log = Path(os.environ["NEUZOT_SMOKE_DIR"]) / "mouse.log"
pattern = re.compile(rb"\x1b\[<(\d+);(\d+);(\d+)([Mm])")
os.write(1, b"\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[?25l\x1b[2J"
         b"\x1b[2;2H\x1b[48;2;255;0;255m                \x1b[0m"
         b"\x1b[4;2Hleft | alpha beta gamma"
         b"\x1b[5;2Hleft | delta epsilon"
         b"\x1b[6;2Hleft | second line")
buf = b""
with log.open("w", buffering=1) as out:
    while chunk := os.read(0, 512):
        buf += chunk
        while match := pattern.search(buf):
            print(*(v.decode() for v in match.groups()), file=out)
            buf = buf[match.end():]
        buf = buf[-128:]
