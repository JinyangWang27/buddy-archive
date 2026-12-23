"""Records what the real `buddy frames` writes, for the tests. Run it from the repository after `cargo build`:

python3 claude-mod/tests/record.py > claude-mod/tests/recorded.ts
"""

import json
import os
import subprocess
import tempfile
import time
from pathlib import Path

BINARY = Path(__file__).parents[2] / "target/debug/buddy"
LINES = 4


def event(session: str, project: str, kind: str, minutes: int) -> str:
    """One line of a log with made-up content."""
    return json.dumps({
        "v": 1, "id": session, "device": "other", "device_label": "laptop",
        "at": int(time.time() * 1000) - minutes * 60_000 - 5_000,
        "host": "claude", "session": session, "project": project, "kind": kind,
    })  # fmt: skip


def record(events: list[str]) -> list[str]:
    """The first lines of the stream for a log with these events."""
    with tempfile.TemporaryDirectory() as home:
        os.mkdir(f"{home}/events")
        Path(home, "events/other.jsonl").write_text("".join(line + "\n" for line in events))
        environment = {**os.environ, "BUDDY_HOME": home}
        with subprocess.Popen([BINARY, "frames"], stdout=subprocess.PIPE, text=True, env=environment) as child:
            assert child.stdout
            lines = [child.stdout.readline() for _ in range(LINES)]
            child.terminate()
    return lines


print("// Output of `buddy frames`, written by record.py. Do not edit.\n")
for name, events in {
    "CALM": [event("a", "site", "working", 0), event("b", "docs", "working", 1)],
    "WAITING": [
        event("a", "site", "finished", 7),
        event("b", "buddy", "needs_you", 2),
        event("c", "docs", "working", 0),
    ],
}.items():
    print(f"export const {name} = [")
    for line in record(events):
        print(f"  {json.dumps(line, ensure_ascii=False)},")
    print("]\n")
