# Progression

A Buddy grows with what it is for: agents that finish, and a user who comes when one waits. XP and level are implemented. `buddy level` prints them, and the [views](#where-it-shows) show the level. [Mastery](#planned--mastery) is planned.

XP is not stored anywhere. It is worked out from the [event logs](domain-model.md#events) each time. [Decision 010](decisions/010-xp-from-the-event-logs.md) gives the reasons.

## What earns XP

This is rule set 1.

| What | Counted when | XP |
| --- | --- | --- |
| Turn finished | A session records `finished`, and its event before that is not `finished` too. So an end that is reported twice earns once. | 10 |
| Request answered | A session records `needs_you`, and its next event is `working` or `finished`. If it is `ended`, nothing is earned. | 15 |
| Bottle opened | An `opened` event names a `finished` or `needs_you` event in the logs. Each bottle counts once, however often and on whichever device it was opened. | 5 |

- `working` events earn nothing. Time and tokens carry no reward.
- There is no penalty for being away.
- An `opened` event is no step of the session it names. It never stands between two events of that session.
- The order of a session's events is their position in the log of its device. Clocks play no part.
- The [merge rules](decisions/004-event-logs.md#merge-rules) apply. An event that is read twice counts once.

Buddy sees events, not reasons. So the counts are close, but not exact:

- After a refusal, the session goes on as well, so a refused request counts as answered.
- When Codex reviews a request itself, it still counts as answered, although nobody was asked. Codex [does not tell these cases apart](agent-integration.md#known-limits-of-codex).
- Interrupting Codex records `ended`. The turn earns nothing, and neither does a request that was waiting. Interrupting Claude Code records nothing, so a request that was waiting counts as answered with the next prompt.
- Several requests in a row without an event between them count as one answer.
- If something makes a session go on after its turn ended, such as a background subagent that calls a tool, its next `finished` counts as another turn.

## Level

A Buddy starts at level 1 with 0 XP. Going from level n to the next one costs 100 × n XP. So level L starts at 50 × L × (L − 1) XP. There is no top level.

| Level | Starts at |
| --- | --- |
| 1 | 0 |
| 2 | 100 |
| 3 | 300 |
| 4 | 600 |
| 5 | 1000 |
| 10 | 4500 |
| 20 | 19000 |

Access to skills and system permissions remains independent of level.

## Where it shows

| View | What it shows |
| --- | --- |
| `buddy watch`, also as a [strip](agent-integration.md#the-strip) | `Lv 6 ▰▱▱▱▱▱▱▱` at the right end of the sky, in panes of at least 40 columns and 10 rows. Smaller ones stay quiet. A strip asks for 8 rows, so it shows the level only if you make it higher. |
| [Inside Claude Code](agent-integration.md#the-level), above the prompt | The same beside the button |
| Inside Claude Code, with `/pet` | The same and the XP |

The bar has eight steps. A step is filled once it is complete, so a full bar never shows.

**When the level rises** while a view is open, it says `Level 7!` in the place of the level for ten seconds.

- The first level a view sees is where it starts. Opening a view never celebrates.
- Several levels at once, as after a sync, are one moment with the newest level.
- A level that was lost, for example with a deleted log, and comes back is no news.
- A session that needs you comes first. The Buddy waves and the bottles arrive as always, also during the moment.
- `buddy level` has no such moment. It remembers nothing.

## The command

`buddy level` prints:

```text
Level 6
1570 XP, 530 more for level 7
155 turns finished, 1 request answered, 1 bottle opened
```

`buddy level --json` writes one JSON object to stdout:

| Field | Meaning |
| --- | --- |
| `rules` | Number of the rule set, currently 1 |
| `level` | The level |
| `xp` | Total XP |
| `level_xp` | The total at which this level started |
| `next_level_xp` | The total at which the next level starts |
| `finished` | Turns finished |
| `answered` | Requests answered |
| `opened` | Bottles opened |

The command writes no files and starts no sync. Without any logs, it is level 1 with 0 XP. A log that cannot be read is left out, as in the other commands.

## What follows from this

- Devices that hold the same logs show the same level. Until a [sync](sync.md) has brought the latest events, they can differ.
- Events from before this feature count too.
- A later change of the numbers changes everyone's total when they update. It gets a new rule set number.
- Two devices with different versions of Buddy can show different levels until both are updated.
- If a log is deleted, what it earned is gone. If logs are compacted one day, the counts must be carried forward.

## Planned — mastery

Nothing in this section is implemented. It needs [skills](skills.md), and a design of its own for counting an execution once.

- Mastery is tracked per learned skill. Learning a skill twice changes nothing.
- A successful execution counts once, also when it is reported twice or retried.
- A run that failed, was cancelled or was denied counts nothing.
- Only the executor confirms that a skill completed. A hook that sees the same work cannot count it again.

For example, Levey learns a skill that needs a repository. Execution A succeeds, and both the CLI and a host hook observe it. After a restart, it still counts once. Execution B fails outside a repository and counts nothing. Two different executions that complete at the same moment both count.

Future evolution may change appearance or behavior.
