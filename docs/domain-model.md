# Domain model

## Implemented

| Concept | Identity and scope | Invariant |
| --- | --- | --- |
| Device | Random device ID | Writes only its own log. Every event carries the ID, but the file that holds it never syncs. |
| Device name | One per device, chosen by the user | 1 to 32 characters without control characters. Only a label, never an identity. Never taken from the host name. |
| Event | Unique event ID and schema version | Never changes once written. Counts once, however often it is read. |
| Session | Device, host and host session ID | All its events come from one device, in the order of that device's file. |
| Bottle | ID of the event that left it | At most one per session, for its latest needs-you or finished state. |
| Pane | Host and host session ID, on one device | Comes only from the environment of this device's own processes: the hook's or, for Codex in its shared server, that of [the one Codex process in the session's folder](agent-integration.md#the-pane-of-a-codex-session), and is then marked as inferred. Never syncs, and never part of an event. |
| Buddy | Stable Buddy ID, shared by the devices that hold its hatch | The [earliest valid hatch](decisions/011-identity-from-the-event-logs.md) in all logs. A later hatch changes nothing, and neither does changing projects. Its name is the one of its latest valid rename, else the one it hatched with. Renaming changes nothing else. Never stored apart from the logs. |
| Progression | The event logs a device holds | XP and level follow from the events alone, under a numbered [rule set](progression.md). Never stored, never an event, and never a permission. |
| Journal | The event logs a device holds, and the days of the device that shows it | Counts follow from the events alone. Never stored, never an event. |
| Species | Stable catalog key | Appearance and animations never grant permissions. |

### Events

| Field | Meaning |
| --- | --- |
| `v` | Schema version, currently 1. Readers skip versions they do not know. |
| `id` | Unique event ID |
| `device`, `device_label` | Device ID, and the [name of the device](sync.md#labels) when it wrote the event. Older lines may hold the host name, so a view shows this device's own events under its current name. |
| `at` | Milliseconds since the Unix epoch by the writer's clock |
| `host`, `session` | `claude` or `codex`, and the host's session ID |
| `project` | Last part of the session's working directory |
| `kind` | `working`, `needs_you`, `finished`, `ended`, `opened`, `hatched` or `renamed`. Readers skip kinds they do not know. |
| `bottle` | Only for `opened`, the ID of the event whose bottle was opened |
| `buddy`, `name` | For `hatched`, the new Buddy ID. For `renamed`, the ID of the Buddy that gets the name. The name has 1 to 32 characters without control characters. |
| `species` | Only for `hatched`, one of the five species. A reader ignores a hatch or a rename that breaks these rules. |

An opened event carries the host, session and project of its bottle. Its device is the one where the bottle was opened. A hatched or renamed event belongs to no session, so its host, session and project are empty.

### The Buddy

`buddy hatch [NAME] [--species S]` hatches one, by default Levey the sprout. If the views draw [a pet of the user's own](agent-integration.md#your-own-pet), the answers of `buddy hatch` and `buddy status` leave the species out of the name: `Levey has hatched. It is drawn as your own pet dragon.` The species then only stands in for that pet, for example on a device without it. `buddy status` says so in its last line, `Drawn as your own pet dragon, and as the sprout where that cannot be drawn`, and `buddy hatch` if `--species` was given. If the logs hold a Buddy already, it writes nothing. If a log cannot be read, it fails and writes nothing, because that log may hold one. After hatching it reads the logs again, and says so if an older hatch counts instead.

`buddy rename NAME` gives it another name, on every device that holds the event. The [latest rename](decisions/011-identity-from-the-event-logs.md#later-changes) counts. The species, the ID and the level stay. If it has that name already, or there is no Buddy or a log cannot be read, nothing is written, and in the last two cases the command fails. Afterwards it reads the logs again, and says so if another name counts instead. A `buddy frames` that runs sends the new name after its next look at the logs. The live view of `buddy watch` shows no name.

`buddy status` prints who it is and writes nothing either. A log it cannot read is named on stderr, only the first if there are several, and the answer comes from the others. `buddy status --json` writes one JSON object to stdout:

| Field | Meaning |
| --- | --- |
| `v` | Version of the answer, currently 1 |
| `buddy` | `null` without a Buddy. Otherwise its `id`, `name`, `species`, `hatched_at` in milliseconds since the Unix epoch, and `hatched_on`, the name of the device. |
| `level`, `xp` | Those of [`buddy level`](progression.md#the-command) |
| `own_pet` | Only if `pets/` in the data directory holds a folder. `drawn` is the ID of [your own pet](agent-integration.md#your-own-pet) that views draw if nothing is chosen, or `null` for a species. `why_not` then says why, else it is `null`. |

`buddy watch` and `buddy frames` draw its species unless `--species` names another or [a pet of the user's own](agent-integration.md#your-own-pet) takes its place. [The mod](agent-integration.md#inside-claude-code) follows them.

### State

| Kind | Session | Bottle |
| --- | --- | --- |
| `working` | Works | Removed |
| `needs_you` | Waits for the user, and the Buddy waves | Replaced by a needs-you bottle |
| `finished` | Rests | Replaced by a finished bottle |
| `ended` | Over, or its turn was interrupted in Codex | A needs-you bottle is removed, a finished one stays |
| `opened` | Unchanged, so the Buddy keeps waving | Removed on every device |

**Which bottle comes first** One rule in `src/events.rs` orders every list of bottles and every choice of one. Bottles of sessions that need you come first, the longest wait before the others. Then come the finished ones, the latest first, because you want what has just finished and old ones are stale. If two events have the same time, the lower event ID goes first. The order in which logs are read plays no part.

These limits live in `src/events.rs`:

| Limit | Value | Effect |
| --- | --- | --- |
| Heartbeat | 1 minute | A tool call in a session that already works is recorded again after this long. |
| Stale work | 10 minutes | A working session without an event no longer counts as working. |
| Nap | 10 minutes | Without any event for this long, the Buddy [naps](#napping). |
| Expiry | 12 hours | Bottles disappear and waving stops, also when a session never reported its end. |

### Napping

The Buddy naps while no session waits or works and the last event is at least 10 minutes old. That shows that nothing is happening.

- It comes after waiting and before everything else. Unopened bottles do not keep it awake.
- Any new event in any log wakes it, also an opened bottle or one from another device.
- Before the first event it is awake.
- An event 10 minutes or more ahead of the clock does not end the quiet until then. Otherwise a device with a wrong date would keep the Buddy awake. This is only about the quiet time. A session that the views count as waiting or working keeps the Buddy awake, also one from a device whose [clock is ahead](sync.md#open-questions).

### The journal

The journal counts the finished turns of today and of the seven days before, from all devices. `src/journal.rs` holds its rules.

- It counts the same turns that [earn XP](progression.md#what-earns-xp), through one shared function. An end that is reported twice counts once, on the day of the first report.
- A day goes from midnight to midnight where the view runs. The caller supplies these moments. So two devices in different time zones can put the same turn on different days.
- The day of a turn follows from the clock of the device that recorded it. A turn dated tomorrow or later is left out until that day.

| Finished today | Sandcastle |
| --- | --- |
| 0 | None |
| 1 | A mound |
| 3 | A tower |
| 10 | A wall around the tower |
| 30 | Two corner towers |
| 60 | All towers higher |
| 120 | A flag. This is the last stage. |

The first turn shows at once. After that the steps get wider, so that a light day and a heavy one both have something to build.

A past day with 1 to 99 finished turns leaves a scallop, and one with 100 or more a starfish for a big day. A day without any leaves its place empty. There is no streak and no number, and nothing is lost by being away.

## Planned

| Concept | Identity and scope | Invariant |
| --- | --- | --- |
| Skill definition | Skill ID and version | Declares inputs, result shape and required capabilities. |
| Learned skill | Buddy ID and skill ID | Learning twice is harmless. Availability depends on local installation and policy. |
| Mastery | Buddy ID and skill ID | A successful execution contributes at most once. |
| Execution | Unique execution ID | Only internal accounting retries reuse the ID. A new invocation gets a new ID. |
| Workspace | Device-local reference | Resolve the workspace per request, never from the last active session. |

## Boundaries

The pet owns learned abilities and mastery. The device owns installed implementations, credentials, paths and grants. A learned skill may be unavailable on another machine.

Use stable IDs independent of display names, timestamps and paths. Keep execution results separate from journal metadata. Project memory and autonomous tasks are future concepts.
