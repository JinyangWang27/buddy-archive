# Domain model

| Concept | Identity and scope | Invariant |
| --- | --- | --- |
| Buddy | Stable Buddy ID, one per local profile in v0.1 | Renaming or changing projects preserves identity. |
| Species | Stable catalog key | Appearance and animations never grant permissions. |
| Progression | Buddy ID | Level follows awarded XP under a versioned rule set. |
| Skill definition | Skill ID and version | Declares inputs, result shape and required capabilities. |
| Learned skill | Buddy ID and skill ID | Learning twice is harmless. Availability depends on local installation and policy. |
| Mastery | Buddy ID and skill ID | A successful execution contributes at most once. |
| Execution | Unique execution ID | Only internal accounting retries reuse the ID. A new invocation gets a new ID. |
| Session | Host, device and host session ID | Several sessions can share one Buddy. Closing a session preserves progression. |
| Project | Device-local workspace reference | Resolve the workspace per request, never from the last active session. |
| Event | Unique event ID and schema version | Preserve origin and occurrence time. A completion also carries the execution ID. |

## Boundaries

The pet owns learned abilities and mastery. The device owns installed implementations, credentials, paths and grants. A learned skill may be unavailable on another machine.

Use stable IDs independent of display names, timestamps and paths. Keep execution results separate from journal metadata. Project memory, autonomous tasks and synchronized profiles are future concepts.
