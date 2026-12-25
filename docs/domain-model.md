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
| Progression | The event logs a device holds | XP and level follow from the events alone, under a numbered [rule set](progression.md). Never stored, never an event, and never a permission. |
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
| `kind` | `working`, `needs_you`, `finished`, `ended` or `opened` |
| `bottle` | Only for `opened`, the ID of the event whose bottle was opened |

An opened event carries the host, session and project of its bottle. Its device is the one where the bottle was opened.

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
| Expiry | 12 hours | Bottles disappear and waving stops, also when a session never reported its end. |

## Planned

| Concept | Identity and scope | Invariant |
| --- | --- | --- |
| Buddy | Stable Buddy ID, shared by the devices that adopt it | Renaming or changing projects preserves identity. |
| Skill definition | Skill ID and version | Declares inputs, result shape and required capabilities. |
| Learned skill | Buddy ID and skill ID | Learning twice is harmless. Availability depends on local installation and policy. |
| Mastery | Buddy ID and skill ID | A successful execution contributes at most once. |
| Execution | Unique execution ID | Only internal accounting retries reuse the ID. A new invocation gets a new ID. |
| Workspace | Device-local reference | Resolve the workspace per request, never from the last active session. |

## Boundaries

The pet owns learned abilities and mastery. The device owns installed implementations, credentials, paths and grants. A learned skill may be unavailable on another machine.

Use stable IDs independent of display names, timestamps and paths. Keep execution results separate from journal metadata. Project memory and autonomous tasks are future concepts.
