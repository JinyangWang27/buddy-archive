# Roadmap

Someone running several coding agents cannot see which one is waiting for them. The first milestone proves that a Buddy in a side pane can tell them. Doing work itself comes later. Each row describes an independently reviewable change. Sequence numbers indicate dependencies, not reserved PR numbers.

## v0.1

Steps 1 and 2 are implemented.

| Step | Deliverable | Acceptance criteria |
| --- | --- | --- |
| 1 | Event log, Claude Code hook and bottles (implemented) | `buddy hook claude` appends at most one event per payload, writes nothing to stdout and always exits 0. A second device's log in the directory gives the same state in either read order. `buddy watch` waves within about half a second of a needs-you event. Bottles arrive with the water, and opening one clears it for every reader of the logs. |
| 2 | Jump to the session (implemented) | The hook records the terminal pane ID from its environment, `REX_BLOCK` in Rex and `TMUX_PANE` in tmux. Elsewhere it stays empty. Opening a bottle on the device that owns the session focuses that pane. On any other device, or without a pane ID, it shows the text line as in step 1. The pane ID stays in a device-local file outside `events/` and never enters the synced log. On the device that owns them, the jump tells two sessions in the same repository apart. On other devices, and without a pane ID, their text is still identical. With every bottle opened, Enter returns to a session that still waits and records nothing. |
| 3 | Consented install and removal | `buddy connect claude` previews the hook entries, asks before writing, preserves existing settings and can be repeated safely. Disconnecting removes only its own entries. Codex follows with the same criteria. Document supported versions and host-specific limits. |
| 4 | Sync transport | Two devices share `events/` through a [user-chosen synced folder](sync.md#planned-transports). A bottle opened on one disappears on the other. Measure how long "needs you" takes to arrive. Verify that nothing outside `events/` leaves the device. |
| 5 | Hatch and identity | Hatch a named Buddy with `--species` accepting `glint`, `sprout`, `ripple`, `ember` or `pebble` (default `sprout`). Reject unknown species before writing. `buddy status` in another process reports the same identity. A second hatch preserves existing data. A second device can adopt the same Buddy. |
| 6 | The beach as a journal, and the remaining poses | Sandcastles and shells show past work, derived from the logs. A visible working state separates several busy sessions from none, and a napping pose shows that nothing is happening. The beach follows the real time of day. Small panes stay quiet. |
| 7 | Release | Test a clean install and upgrade on each declared platform. Publish installation, recovery and integration instructions alongside tested binaries. |

## After v0.1

These stages keep their existing specifications. Their order is fixed, their details are not.

| Stage | Deliverable | Acceptance criteria |
| --- | --- | --- |
| Progression | [XP and mastery](progression.md) | A fixture completion updates XP and mastery once across concurrent retries and across devices. An interrupted write leaves no partial award. |
| Skills | First [useful skill](skills.md) | Prefer structured test-failure extraction over `git-summary`. Benchmark direct agent use against delegated execution before claiming savings. A failed run returns a clear error with no award. |
| MCP | [Typed access](agent-integration.md#mcp-and-workspace-grants) to the same skill | Invoke it through stdio MCP and CLI with equal results. Test absent and revoked grants, a sibling path and a symlink escape. Verify denial before inspection with zero XP, a single award per execution and no terminal output on the protocol stream. |

Later still, each after its own design review:

- External tools and downstream MCP workflows with enforceable permissions. Add a scheduler only when a skill needs to outlive its caller.
- Branching evolution, species earned from how you work, and optional model-backed skills.

## Decisions still open

Playtest species artwork, the wave and the XP curve. Define supported OS and host versions from integration tests. Settle the [open questions about sync](sync.md#open-questions) before step 4.
