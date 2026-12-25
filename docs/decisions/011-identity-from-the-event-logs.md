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
- Compacting must also keep the rename that counts.

## Later changes

**Renaming.** `buddy rename` adds an event of the kind `renamed` with the Buddy ID and the new name. The hatch stays as it is. Of the valid renames of the Buddy that counts, the latest by its time gives the name, and the higher event ID if two times are equal. Without one, it is the name it hatched with.

- **The latest and not the earliest,** because a name is meant to be changed. Two devices that rename before they sync agree after it, whatever the order in which they read the logs.
- **A rename belongs to one Buddy ID.** If that Buddy loses to an earlier hatch, its new name is lost with it.
- **Checked when read,** by the same rules as the name in a hatch. An invalid rename counts for nothing, and the one before it does.
- **The new event is never older than the name it replaces.** Its time is that of the clock, or a millisecond after the rename that counts so far if that is later. Otherwise a device whose clock runs ahead could give a name that no other device can change until that time has come. So the `at` of a rename can lie ahead of the clock that wrote it. Nothing else uses it.
- **Two devices that do not know of each other's rename** can still have clocks that differ. Then the one whose clock is ahead wins, also if it was renamed first.
- **Versions that do not know it** skip the line and go on showing the name before. Tried with a build of the version before: with a rename in the logs, `status`, `level`, `watch`, `frames`, `open` and `hatch` work as without it.
