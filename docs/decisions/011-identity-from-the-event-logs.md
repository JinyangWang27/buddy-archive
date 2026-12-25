# 011 — Identity from the event logs

**Status** Proposed

A Buddy should have a name, a species and an ID that stay the same in every process and on every device of its user. [Sync](../sync.md) left open how a second device adopts an existing Buddy instead of hatching its own.

## The earliest hatch

`buddy hatch` adds one event of the kind `hatched` to the log of the device, with a new Buddy ID, a name and a species. Nothing else is stored. The Buddy is the earliest valid `hatched` event in all logs, by its time, and by the lower event ID if two times are equal.

- The logs sync, so a second device adopts the Buddy by syncing. There is no command for it.
- The result does not depend on the order in which files are read. Devices that hold the same logs have the same Buddy.
- Two devices that hatched before their first sync agree after it, on the earlier Buddy. The later hatch stays in its log and counts for nothing.
- If the logs already hold a Buddy, `buddy hatch` writes nothing and says who is there.
- A hatch earns no [XP](010-xp-from-the-event-logs.md) and is no event of a session. XP belongs to the logs, not to one Buddy ID, so nothing is lost when two devices agree on one.

The time of an event otherwise never orders events of [different devices](004-event-logs.md#merge-rules). Here it does, because a hatch has no other order. It only has to choose the same one everywhere. A device whose clock is wrong can win with the later hatch, and all devices still agree.

## Checked when read

A log can come from another device, so what `buddy hatch` accepts proves nothing about it. Every reader checks the event: the ID must be a UUID in lowercase, the name must have 1 to 32 characters without control characters and no space around it, and the species must be one of the five. Otherwise the event does not count, and the next valid one does. The name never becomes a path or a command.

## Versions that do not know it

The schema version stays 1. A Buddy from before this change skips a line of a kind it does not know, in every command. It was tried with a build of the version before: with a hatch in the logs, `buddy level`, `buddy watch`, `buddy frames` and `buddy open` work as without it. Its sync takes the line in from others and sends it on unchanged. After an update the Buddy is there.

A sixth species would be different. Versions that do not know it would skip that hatch and could choose a later one. So a new species needs more than a new entry in the list.

## Alternatives

**A file with the identity**, synced beside the logs, would have two writers. Two devices could replace each other's file.

**A command to adopt a Buddy** by its ID would ask the user to do what the logs already allow.

**The lowest Buddy ID** would need no clock. It was not chosen, because a device that joins later could then replace a Buddy that has been there for months.

## Consequences

- A device that hatched its own Buddy before its first sync can see it replaced by an earlier one.
- Whoever can write to the logs can replace the Buddy with an earlier hatch. They can already [open any bottle](../sync.md#open-questions).
- Compacting logs one day must keep the hatch that counts. Deleting its log takes the Buddy away.
- Renaming can follow as an event of its own that names the Buddy ID and the new name, where the latest one counts. The ID and the hatch stay as they are.
