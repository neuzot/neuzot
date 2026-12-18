#!/usr/bin/python3
"""Lab-only wpctl and brightnessctl, with one durable record for every write."""
import os
import sys
from pathlib import Path

tool = Path(sys.argv[0])
os.chdir(tool.parent)
args = sys.argv[1:]
state = Path("levels")
if not state.exists():
    sys.exit(1)

volume, muted, mic, backlight = map(int, state.read_text().split())
if tool.name == "wpctl":
    if args == ["status"]:
        print("Audio\nSinks:")
        print(f"* 7. Output [vol: {volume / 100:.2f}{' MUTED' if muted else ''}]")
        print(f"Sources:\n* 8. Input [vol: 0.60{' MUTED' if mic else ''}]\nStreams:")
        sys.exit()
    if args[0] == "get-volume":
        source = args[1] == "@DEFAULT_AUDIO_SOURCE@"
        level, quiet = (60, mic) if source else (volume, muted)
        print(f"Volume: {level / 100:.2f}{' [MUTED]' if quiet else ''}")
        sys.exit()
    if args[0] == "set-volume":
        volume += 5 if args[-1] == "5%+" else -5
    elif args[0] == "set-mute":
        if args[1] in ("8", "@DEFAULT_AUDIO_SOURCE@"):
            mic ^= 1
        else:
            muted ^= 1
    else:
        sys.exit(1)
elif args == ["-c", "backlight", "-m", "info"]:
    print(f"screen,backlight,{backlight},{backlight}%,100")
    sys.exit()
elif args[:3] == ["-c", "backlight", "set"]:
    backlight += 5 if args[-1] == "+5%" else -5
else:
    sys.exit(1)

with open("writes", "a") as log:
    print(tool.name, *args, file=log)
tmp = Path(f"levels.{os.getpid()}")
tmp.write_text(f"{volume} {muted} {mic} {backlight}")
tmp.replace(state)
