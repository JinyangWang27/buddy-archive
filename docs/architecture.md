# Architecture

Buddy is one Rust package with one binary. Hooks write events, `buddy watch`, `buddy frames`, `buddy open`, `buddy level` and `buddy status` read them, and no service runs in between. If [sync](sync.md) is set up, hooks and views start short background runs of `buddy sync`, which exchange copies of the logs with other devices. If the [strip](agent-integration.md#the-strip) is on, hooks also start short runs that open `buddy watch` beside a session. A [mod](agent-integration.md#inside-claude-code) draws what `buddy frames` sends inside Claude Code and calls `buddy open`. [`buddy connect`](agent-integration.md#set-it-up) adds the hooks to the settings of a host, and takes no part after that.

```mermaid
flowchart LR
    Host[Claude Code or Codex] -->|payload on stdin| Hook[buddy hook]
    Hook -->|append| Own[events/this-device.jsonl]
    Own --> Fold[Fold]
    Own -->|copy| Sync[buddy sync]
    Hook -.->|starts| Sync
    Hook -.->|starts| Strip[buddy strip open]
    Strip -->|split| Terminal
    Watch -.->|starts| Sync
    Frames -.->|starts| Sync
    Open -.->|starts| Sync
    Sync <-->|git| Remote[private repository]
    Sync -->|checked copy| Other
    Other[events/other-device.jsonl] --> Fold
    Fold --> Watch[buddy watch]
    Watch -->|opened| Own
    Fold --> Frames[buddy frames]
    Frames -->|pixels and state| Mod[mod in Claude Code]
    Hook -->|pane| Panes[panes.json]
    Panes --> Watch
    Watch -->|focus| Terminal[Rex, tmux or cmux]
    Mod -->|button or command| Open[buddy open]
    Fold --> Open
    Fold --> Level[buddy level and status]
    Hatch[buddy hatch] -->|hatched| Own
    Rename[buddy rename] -->|renamed| Own
    Hatch -.->|starts| Sync
    Rename -.->|starts| Sync
    Panes --> Open
    Open -->|opened| Own
    Open -->|focus| Terminal
```

| Layer | Module | Responsibility |
| --- | --- | --- |
| domain | `events` | Event types, the order in which every fold reads the logs, the fold of the state, what to open next and every time limit. Time and IDs come from outside. |
| domain | `progression` | Count what earns [XP](progression.md) in the logs, turn it into a level, and tell a running view when that rose. Every number of the rule set is here. |
| domain | `journal` | Count the finished turns of today and of the seven days before, and turn them into a [castle and shells](domain-model.md#the-journal). Where a day starts comes from outside. |
| domain | `identity` | Find the [Buddy](decisions/011-identity-from-the-event-logs.md) in the logs, and check every value of a hatch. |
| domain | `pet` | Cut a sprite sheet into pictures and choose one from the state and the time. Files come from outside. |
| infrastructure | `store` | Data directory, device ID, log files, pane record, device name, sync setup, request and record, the switch and record of strips, files of a pet and clock. |
| infrastructure | `pane` | Recognize the terminal pane from a set of variables and run the terminal's commands to focus it. |
| infrastructure | `codex` | Tell whether Codex has a terminal of its own, and else [find its pane](agent-integration.md#the-pane-of-a-codex-session) among the processes of this device. |
| infrastructure | `rex` | Every command of Rex that Buddy runs, and what its answers mean, for the jump and the strip. |
| infrastructure | `cmux` | The same for cmux, and how high a strip should be there. |
| infrastructure | `program` | Find the command of a terminal: on the `PATH`, else where that terminal keeps it. Shared by `rex` and `cmux`. |
| infrastructure | `background` | Start a hidden command of this binary without waiting, leave the terminal, and stop on signals. Shared by `sync` and `strip`. |
| infrastructure | `config_file` | A settings file of another program. Follow links to it, keep a backup and replace it as a whole. |
| infrastructure | `json` | Parse JSON that will be written again, and refuse repeated keys, which would get lost. |
| infrastructure | `git` | The [git transport](sync.md#the-git-transport). Run `git` with deadlines in a repository of its own. |
| application | `sync` | The [exchange](sync.md#the-contract-of-a-transport) that every transport shares, its trait, the commands of `buddy sync`, and [when it runs by itself](sync.md#syncing-by-itself). Hooks and views ask for a sync here. |
| application | `open` | Open the next bottle and find its pane, shared by `buddy watch` and `buddy open`. Also the JSON answer of `buddy open`. |
| application | `level` | The command `buddy level`, as text or as one JSON object. |
| application | `choice` | Decide [which pet is drawn](agent-integration.md#your-own-pet), for `watch`, `frames` and `status`, and what a pet of your own does in a state. |
| application | `hatch` | The commands `buddy hatch`, `buddy rename` and `buddy status`, the last as text or as one JSON object. |
| application | `strip` | When a [strip](agent-integration.md#the-strip) opens, when it leaves and which windows go without. The commands of `buddy strip`. |
| application | `connect` | The commands `buddy connect` and `buddy disconnect`: preview, question and result. Its `Host` holds what is particular to one agent program: the settings file, the entries, and what to tell the user before and after a change. |
| application | `entries` | Which hooks are Buddy's own, and how to add, update and remove them in parsed settings. No files and no terminal. |
| presentation | `main`, `hook` | Parse commands with clap and translate host payloads into events. The hosts share one handler and differ in their event names and in when a pane counts. |
| presentation | `watch` | Terminal loop, keys and the plain text fallback. |
| presentation | `frames` | The pet and the state as a stream for the mod. Clock and process end stay here. |
| presentation | `beach`, `species` | Draw the scene. Rendering is a pure function of area, time, look or picture, and scene state, which includes the time of day and the journal. The pet without the beach is one of time, look and pose. |
| presentation | `daylight` | The colors of the beach, the sun and the moon for a [time of day](#time-of-day). |
| presentation | `nap` | The "z"s of a nap, their pace and their place at the head of a pet, for the beach and for pictures. |
| presentation | `sprite` | Scale the pictures of a pet of your own to the room it has on the beach. |
| presentation | `claude-mod/` | TypeScript. Keep `buddy frames` running, turn pixels into cells or an image, lay out text and run `buddy open` when asked. No art, animation or session rules. |

Introduce a trait where substitution or testing needs one. There are two, `Transport` in `sync` and `Terminal` in `strip`.

## Data directory

`BUDDY_HOME` if set. Otherwise `~/Library/Application Support/buddy` on macOS, `%LOCALAPPDATA%\buddy` on Windows, and `$XDG_DATA_HOME/buddy` or `~/.local/share/buddy` elsewhere.

| Path | Content | Leaves the device |
| --- | --- | --- |
| `device-id` | Random ID, created when it is first needed | Never |
| `device-name` | The name set with `buddy device-name`. If it is missing or invalid, the name is `device-` and the first four characters of the device ID. | Only the name, as the [label](sync.md#labels) of events |
| `events/<device-id>.jsonl` | One [event](domain-model.md#events) per line. This device appends only to its own. The others are [copies that arrived](sync.md#the-contract-of-a-transport), replaced as a whole. | A copy of its own, if sync is set up |
| `hatch.lock` | Empty, held while a Buddy hatches or is renamed | Never |
| `panes.json` | The [terminal pane](agent-integration.md#jump-to-the-pane) of each of the 200 sessions with the latest events, and whether it was inferred. While a hook looks for the pane of a Codex session, the ID of that search. | Never |
| `panes.lock` | Empty, held while a hook replaces `panes.json` | Never |
| `strip-on` | Empty, there while [strips](agent-integration.md#the-strip) are on | Never |
| `strips.json` | For each of the 200 windows of Rex and workspaces of cmux whose strip changed last, its ID, the block or surface ID of the strip, and whether it is open, leaving or dismissed. Only the user may read it. | Never |
| `strips.lock` | Empty, held while a strip opens or `strips.json` is replaced | Never |
| `sync.json` | The transport and its address, which can hold a token. Only the user may read it. | Never |
| `sync/git/` | A bare repository for the [git transport](sync.md#the-git-transport). It can be fetched again. | Only this device's branch |
| `sync.lock` | Empty, held during a sync | Never |
| `sync.wanted` | Empty, there while something recorded here waits to be sent | Never |
| `sync-background.lock` | Empty, held by the one process that syncs in the background | Never |
| `sync-status.json` | When the last sync was tried and when it last worked, how many failed since, and the last reason. Never the address. Only the user may read it. | Never |
| `pets/<id>/` | A [pet of your own](agent-integration.md#your-own-pet), `pet.json` and its sprite sheet. Buddy only reads it. | Never |

An append is a single write to a file opened in append mode, so lines from concurrent hooks stay whole. If an earlier write was cut off, the next one starts on a new line. [Decision 004](decisions/004-event-logs.md) records the merge rules.

`panes.json` is replaced as a whole, so readers never see a part. A hook waits at most about 0.2 seconds each time it takes the lock, and an error there never costs the event. A damaged file counts as empty. The same goes for `strips.json`, which hooks never touch themselves.

## Windows

Windows is not a supported platform. Buddy compiles there with Rust 1.101 or later, and CI runs the tests that need no Unix terminal, signals or shell scripts.

| Part | State |
| --- | --- |
| Hook, event log, locks, hatch, level | Tested in CI |
| Sync with git | Tested in CI, also that a hook does not wait for it. A command that is given up ends, but not what it started, such as git's helper for https. That needs a job object. |
| `buddy connect claude` | Tested in CI through Git Bash. Without Git for Windows, Claude Code uses PowerShell, where the entries fail. That needs entries without a shell. |
| `buddy connect codex` | Refuses. It needs a command for the shell that Codex uses there. |
| `buddy frames` | Tested in CI only that it starts and ends with its reader. It does not notice the end of its parent. |
| `buddy watch` | Compiles, never tried in a terminal. Its tests need a Unix one. |
| Time of day and journal | Always noon, and the days of UTC. Windows has no time zone files, so Buddy would have to bring them. |
| Jump and strip | None. Buddy knows no terminal program there. |
| The pane of a Codex session | None. Nobody looks into other processes there. |
| The mod | Never tried |

## The live view

`buddy watch` looks for new events every 250 ms. It reads each file from where it stopped, and from the start if the file shrank or was replaced. It folds all events again only when something changed, for the sessions, the [level](progression.md) and the [journal](domain-model.md#the-journal). It counts the journal again when a new day starts, too.

A new bottle arrives with the next high water, or with a wave of its own if that is more than 4.5 seconds away. Bottles from before the view opened already lie on the sand. At most five are drawn, fewer in narrow panes, and those that [come first](domain-model.md#state) are chosen. A bottle keeps its place in the picture while the others come and go, unless there are more than fit. So the picture does not show the order. In the quiet strip only the Buddy, the lone wave and arriving bottles move.

### Time of day

The beach has the time of day of the device that shows it, also in the strip and in quiet panes.

| From | To | The beach |
| --- | --- | --- |
| 20:30 | 5:00 | Night: dark sky, stars, the moon and its light on the water |
| 5:00 | 8:00 | Night turns into dawn, which is complete at 6:30, and dawn into day |
| 8:00 | 17:30 | Day |
| 17:30 | 20:30 | Day turns into dusk, which is complete at 19:00, and dusk into night |

- The hours are the same all year and everywhere. Buddy does not know where it is and does not ask, so they are not those of the real sunrise and sunset.
- The time is looked up [in the zone of the device](decisions/012-local-time.md) once a minute. During a change, the colors move on by one small step each minute, so a quiet pane is drawn no more often than before. If the zone cannot be found, it is always noon.
- Only the scenery changes. Buddy, a pet of your own, bottles and boats keep their colors, and the night is bright enough for a dark pet to stand out.
- The level and the "z"s of a nap are dark or pale, whichever can be read better on what is behind them. The sky behind a letter of the level is drawn without sun, moon or star if those would hide it.
- In quiet panes the stars do not twinkle. The moon is a crescent only where it is large enough.
- `BUDDY_TIME=21:30 buddy watch` shows the beach at another time. Anything that is not a time is ignored. It does not move the days of the [journal](#the-journal).
- `buddy frames` and the mod show the pet without the beach, so they have no time of day.

### Napping

When [nothing is happening](domain-model.md#napping), a species lies down with closed eyes and a small and a larger "z" rise from it. [A pet of your own](agent-integration.md#your-own-pet) holds still and gets the same "z"s. On the full beach a species breathes slowly and the larger "z" comes and goes. In quiet panes everything stands still. A strip has room for the small one only.

### Boats

Each session that works is a boat out at sea. When it finishes, the boat is gone and its bottle washes ashore. The sessions are those that `buddy frames` counts as `working`, from all devices, under the same [limit for stale work](domain-model.md#state).

- At most five boats are drawn, between the Buddy and the right edge: 5 in a strip of 80 columns, 2 at 40. If more sessions work, `+3` at the right end of the sea tells how many have no boat. Below 31 columns or 7 rows there is no room for either.
- The place of a boat follows from the device, the host and the ID of its session. If another boat lies there already, it takes the next free one. It stays there while others come and go, until the pane becomes too small for it. So after a restart, boats whose places collided can lie in another order.
- Bottles that float by and the Buddy are in front of the boats. The number waits while a bottle is in its place.
- On the full beach they lie at different distances and bob by a pixel. In quiet panes they stand still, just behind the horizon, with the sail against the sky.

### The journal

The sandcastle is the work of today, and the shells are the seven days before, with a starfish for a big day. The [domain model](domain-model.md#the-journal) says what counts and when the castle grows. At local midnight the tide takes it: it is gone, and the day leaves its shell. If the time zone cannot be found, the days are those of UTC.

| Pane | What it shows |
| --- | --- |
| From 80 columns and 24 rows | The castle at the right end of the sand, and the shells in one row to the left of it. Yesterday is beside the castle, the oldest day furthest left. |
| Below 80 columns or 24 rows, which a strip normally is | Neither. There is no free sand, and small panes stay quiet. |

- Only the size of the pane decides, as for the rest of the beach. A strip that you make large enough shows the journal, too.
- Both lie below the highest wave and the bottles, and leave out the room for a pet of your own. So nothing covers them and they cover nothing.
- Seven shells are wider than the sand between the Buddy and the castle at 80 columns. There the row goes on beyond the Buddy, with the two oldest days at the left edge. In tall panes it passes in front of its feet.
- Each day has its own place, so a day without work is a gap.
- The castle grows with the Buddy in tall panes, as long as the shells keep their room. They grow only where there is room for that too.
- Castle and shells take on the light of the hour, but less than the sand, so that they can be made out at night. Nothing about them moves.
- `buddy frames` and the mod show the pet without the beach, so they have no journal.

Enter opens the most urgent bottle, appends an opened event and [goes to the session's pane](agent-integration.md#jump-to-the-pane) if this device knows it. The jump runs on its own thread and never holds up the view. The text stays until the next key or for 8 seconds, shortened to fit the pane. With no bottles left, Enter shows a session that still waits again and goes to its pane, without another event. If none waits, it says so and how many sessions are working. Without a terminal, `buddy watch` prints one line per unopened bottle and opens nothing.

SIGINT, SIGTERM and SIGHUP end the view and restore the terminal. When its terminal closes, `buddy watch` exits with success. A second thread checks for both every 50 ms and ends the process if the loop is blocked.

## Opening once

`buddy open` reads the logs, opens what Enter would open in `buddy watch`, waits for the jump and writes [one JSON object](agent-integration.md#open-from-a-program). `State::next` in `events` decides what comes next, and `open_next` in `open` records it and finds the pane, for both commands. They differ in what they remember. `buddy watch` knows which text is on screen. `buddy open` is told by its options.

## The stream

`buddy frames` looks at the event logs every 250 ms like `buddy watch`, and at the pet every 125 ms. It writes a line only when one of them changed. The [format](agent-integration.md#the-stream) is versioned. A [pet of your own](agent-integration.md#your-own-pet) is read once at the start, and each of its pictures is sent once. The command opens no bottles and writes no files. If sync is set up, it starts [background syncs](sync.md#syncing-by-itself), which do write.

It runs for as long as someone reads. It ends with success when:

- its stdout is closed, which it checks after every pause, also when there is nothing to write,
- its parent process is gone, even if another process still holds the pipe,
- it receives SIGINT, SIGTERM or SIGHUP, even while a write is blocked because the reader stopped reading.

Every round of its loop sleeps before it looks at stdout, so a closed one cannot make it spin.

## Planned — skill execution

Nothing in this section is implemented. It applies once [skills](skills.md) exist. The storage step needs revision, because [decision 004](decisions/004-event-logs.md) replaced the database as the source of truth. So do the steps about XP, because [decision 010](decisions/010-xp-from-the-event-logs.md) stores no awards.

1. The handler resolves the workspace and learned skill, checks policy and assigns a fresh execution ID per CLI or MCP invocation.
2. Record the activity under its execution ID before starting work. If this fails, stop before execution. The executor returns a bounded result or typed failure.
3. On success, record a uniquely keyed completion and apply its progression once.
4. Report earned XP only after the record is durable. Retry only transient accounting failures within this process, using the same execution ID and a bounded retry budget. Never repeat the skill during retries. On a permanent error or exhausted budget, return `progression_unconfirmed` (nonzero CLI exit or MCP tool error) explaining that the skill produced a result but the award could not be confirmed. After exit there is no accounting retry. A new invocation starts new work.

The journal prevents duplicate awards. It cannot guarantee exactly-once execution of an external side effect. The first skill is read-only. Future mutating tools need their own retry and reconciliation policies.

An MCP process lives for its client connection. No always-on service is required.

## Proposed decisions

- [001 — Rust and terminal interfaces](decisions/001-rust.md)
- [002 — Local-first storage](decisions/002-local-first-storage.md)
- [003 — Deterministic execution](decisions/003-deterministic-runtime.md)
- [004 — Per-device event logs](decisions/004-event-logs.md)
- [005 — The pet inside Claude Code](decisions/005-pet-inside-claude-code.md)
- [006 — Your own pet](decisions/006-your-own-pet.md)
- [007 — Sync transports](decisions/007-sync-transports.md)
- [008 — Who runs sync](decisions/008-who-runs-sync.md)
- [009 — The strip beside sessions](decisions/009-strip-beside-sessions.md)
- [010 — XP from the event logs](decisions/010-xp-from-the-event-logs.md)
- [011 — Identity from the event logs](decisions/011-identity-from-the-event-logs.md)
- [012 — Local time from the time zone files](decisions/012-local-time.md)
