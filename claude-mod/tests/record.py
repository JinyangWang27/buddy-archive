"""Records what the real `buddy frames` and `buddy open` write, for the tests. Run it from the repository after `cargo build`:

python3 claude-mod/tests/record.py > claude-mod/tests/recorded.ts
"""

import json
import os
import struct
import subprocess
import tempfile
import time
import zlib
from pathlib import Path

BINARY = Path(__file__).parents[2] / "target/debug/buddy"
LINES = 5
WIDTH, HEIGHT, ROWS = 8 * 192, 9 * 208, 9


def event(session: str, project: str, kind: str, minutes: int) -> str:
    """One line of a log with made-up content."""
    return json.dumps({
        "v": 1, "id": session, "device": "other", "device_label": "laptop",
        "at": int(time.time() * 1000) - minutes * 60_000 - 5_000,
        "host": "claude", "session": session, "project": project, "kind": kind,
    })  # fmt: skip


def sheet() -> bytes:
    """A made-up pet as a PNG: two frames in every row, each a block of 32 by 40 pixels with a gradient."""

    def pixel(x: int, y: int) -> bytes:
        column, row = x // 192, y // 208
        x, y = x % 192 - 80, y % 208 - 90
        if column > 1 or not (0 <= x < 32 and 0 <= y < 40):
            return bytes(4)
        return bytes([x * 8, y * 6, row * 20 + column * 90, 255])

    def chunk(name: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))

    header = struct.pack(">IIBBBBB", WIDTH, HEIGHT, 8, 6, 0, 0, 0)
    lines = b"".join(b"\0" + b"".join(pixel(x, y) for x in range(WIDTH)) for y in range(HEIGHT))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(lines)) + chunk(b"IEND", b"")


def record(events: list[str], pet: str = "", count: int = LINES) -> list[str]:
    """The first lines of the stream for a log with these events."""
    with tempfile.TemporaryDirectory() as home:
        os.mkdir(f"{home}/events")
        Path(home, "events/other.jsonl").write_text("".join(line + "\n" for line in events))
        if pet == "block":
            folder = Path(home, "pets", pet)
            folder.mkdir(parents=True)
            folder.joinpath("pet.json").write_text(json.dumps({"spritesheetPath": "sheet.png"}))
            folder.joinpath("sheet.png").write_bytes(sheet())
        environment = {**os.environ, "BUDDY_HOME": home}
        arguments = [str(BINARY), "frames", *([f"--pet={pet}"] if pet else [])]
        with subprocess.Popen(arguments, stdout=subprocess.PIPE, text=True, env=environment) as child:
            assert child.stdout
            lines = [child.stdout.readline() for _ in range(count)]
            child.terminate()
    return lines


def answers(events: list[str], count: int) -> list[str]:
    """What `buddy open` answers, called again and again. The sessions are on another device, so it never jumps."""
    with tempfile.TemporaryDirectory() as home:
        os.mkdir(f"{home}/events")
        Path(home, "events/other.jsonl").write_text("".join(line + "\n" for line in events))
        environment = {**os.environ, "BUDDY_HOME": home}
        command = [str(BINARY), "open"]
        return [subprocess.check_output(command, text=True, env=environment, timeout=20) for _ in range(count)]


CALM = [event("a", "site", "working", 0), event("b", "docs", "working", 1)]
WAITING = [
    event("a", "site", "finished", 7),
    event("b", "buddy", "needs_you", 2),
    event("c", "docs", "working", 0),
]

HATCH = json.dumps({
    "v": 1, "id": "h", "device": "other", "device_label": "laptop", "at": int(time.time() * 1000),
    "host": "", "session": "", "project": "", "kind": "hatched",
    "buddy": "00000000-0000-4000-8000-00000000000b", "name": "Momo", "species": "ember",
})  # fmt: skip

ASK = event("00000000-0000-4000-8000-0000000000e1", "buddy", "needs_you", 2)

print("// Output of `buddy frames` and `buddy open`, written by record.py. Do not edit.\n")
for name, lines in {
    "CALM": record(CALM),
    "WAITING": record(WAITING),
    # A Buddy with a name and a species of its own.
    "HATCHED": record([HATCH, *CALM]),
    # A pet of the user's own: two pictures, each shown twice, the level and the state.
    "OWN_PET": record(WAITING, "block", 8),
    # A pet that is not there: the notice, then the species.
    "NO_PET": record(CALM, "nobody"),
    # A bottle, and then the session that still waits.
    "ANSWERS": answers([ASK], 2),
    # An event ID in a shape that Buddy does not make, and nothing else.
    "ODD_ANSWER": answers(WAITING[:1], 1),
    "NO_ANSWER": answers(CALM, 1),
}.items():
    print(f"export const {name} = [")
    for line in lines:
        print(f"  {json.dumps(line, ensure_ascii=False)},")
    print("]\n")
