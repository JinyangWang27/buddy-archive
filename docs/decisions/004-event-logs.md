# 004 — Per-device event logs

**Status** Proposed, XP accounting settled by [010](010-xp-from-the-event-logs.md)

> XP is now worked out from these logs, and duplicate event IDs count once. Nothing about awards is stored.

Buddy shows someone which of their agent sessions is waiting for them, across panes and later across devices. Sync may come early, so the storage must allow it from the start.

Each device appends events to its own file, `events/<device-id>.jsonl`. These files are the source of truth. Shared state is a pure fold over the union of all files in `events/`, and nothing else is needed to rebuild it.

## Merge rules

- Duplicate event IDs count once.
- Skip malformed lines and unknown schema versions. Ignore a final line without a line break until it is complete.
- All events of a session come from one device. Order them by their position in that device's file.
- Never compare clocks across devices to order events. Clocks only decide freshness and expiry, against the local clock. Choosing which bottle comes first compares the times in the events and changes no state.
- There is one exception. Which of several Buddies counts, and which of its names, is decided by the times of the hatches and renames, see [decision 011](011-identity-from-the-event-logs.md).
- An opened event names its bottle by ID, so it needs no ordering.
- The result does not depend on the order in which files are read. When a sync tool leaves a second copy of a device's file, the file named after the device goes first and copies only add events it lacks.

## What never leaves the device

`events/` is the only directory that may be synchronized. The device ID file, terminal panes, full paths, grants, credentials and running processes stay local. Events hold no prompts, notification text, tool names or tool input.

## Consequences

- Sync becomes a file copy, with one change: the copy that leaves carries the [current device name](../sync.md#labels) in every line. See the [sync specification](../sync.md).
- SQLite from [decision 002](002-local-first-storage.md) becomes at most a local cache derived from the logs, added when folding them is too slow.
- Exactly-once XP accounting was deferred here, and [decision 010](010-xp-from-the-event-logs.md) answers it. A fold that ignores duplicate IDs covers awards that are events. Awards tied to a skill execution need their own design.
- Logs only grow until compaction is designed.
- A device ID must never be shared by two devices, because each file relies on having one writer.
