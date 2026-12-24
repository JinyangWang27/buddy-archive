# Roadmap

Someone running several coding agents cannot see which one is waiting for them. Buddy is a triage tool for agent sessions that happens to be a pet, shown inside Claude Code and in a pane of its own. It is not a pet platform. Buddy has no generator, gallery or plugins of its own. A pet made elsewhere can be brought in, see step 4. Doing work itself comes later. Each row describes an independently reviewable change. Sequence numbers indicate dependencies, not reserved PR numbers.

## v0.1

Steps 1 to 5 and step 7 are implemented. Step 6 has its first transport and syncs by itself. Two real devices have synced by hand, not yet by themselves. Step 8 is implemented for Rex, tried once in a live one, and planned for cmux. Step 9 is implemented for Claude Code, not yet tried with a live session, and planned for Codex. Everything else is planned.

| Step | Deliverable | Acceptance criteria |
| --- | --- | --- |
| 1 | Event log, Claude Code hook and bottles (implemented) | `buddy hook claude` appends at most one event per payload, writes nothing to stdout and always exits 0. A second device's log in the directory gives the same state in either read order. `buddy watch` waves within about half a second of a needs-you event. Bottles arrive with the water, and opening one clears it for every reader of the logs. |
| 2 | Jump to the session (implemented) | The hook records the terminal pane ID from its environment, `REX_BLOCK` in Rex, `TMUX_PANE` in tmux and `CMUX_SURFACE_ID` in cmux. Elsewhere it stays empty. Opening a bottle on the device that owns the session focuses that pane. On any other device, or without a pane ID, it shows the text line as in step 1. The pane ID stays in a device-local file outside `events/` and never enters the synced log. On the device that owns them, the jump tells two sessions in the same repository apart. On other devices, and without a pane ID, their text is still identical. With every bottle opened, Enter returns to a session that still waits and records nothing. The jump in cmux was built from the help text, documentation and source of cmux 0.65.2 and still has to be tried in a live one. |
| 3 | The pet inside Claude Code (implemented) | A [mod](agent-integration.md#inside-claude-code) draws the pet above the prompt and, with `/pet`, in a side pane. It is the same pet as in `buddy watch` and waves within about half a second of a needs-you event. Unopened bottles are listed beside it, waiting ones first. `/pet-band` hides the band, also in other open sessions and in later ones. A missing or stopped binary leaves a line of text and is tried again. For a missing one, the band drops the line after a minute. The process ends with its session. |
| 4 | Your own pet, shown as an image (implemented) | Buddy reads a pet in the [sprite sheet layout](agent-integration.md#your-own-pet) that Codex and ChatGPT pets use from its own data directory, detects the filled frames of each row, and maps the idle, waiting, working and review rows to session states. Where Claude Code can draw images, the mod shows it as a picture, elsewhere as a mosaic of the same size. A pet that cannot be read leaves the species and a line that says why. The pet's files stay on the device. Buddy ships no artwork it does not own. Rex shows no images, cmux still has to be tried. |
| 5 | Open and jump from inside Claude Code (implemented) | `/pet-open` and a button in the band and the pane open the most urgent bottle and go to its session, with the same result as Enter in `buddy watch`. A bottle opened there disappears everywhere. Without a known pane, only the text appears. A terminal that hangs is given up after five seconds. |
| 6 | Sync transport (first part implemented) | Two devices exchange copies of their logs through a [private git repository](sync.md#use-a-git-repository). It is set up once and then [syncs by itself](sync.md#syncing-by-itself): hooks and opened bottles send, open views receive. A hook never waits for it. `buddy sync status` tells why it fails. Tests with local repositories show that a bottle opened on one device disappears on the other without a command, that only a copy of the device's own log leaves it, and that the copy carries the current device name instead of the host name. Still to do with two real devices and GitHub: sign in, sync both ways and measure how long "needs you" takes to arrive. [Other transports](sync.md#planned-transports) follow the same contract. |
| 7 | Codex events (implemented) | [`buddy hook codex`](agent-integration.md#codex-hook) records when a Codex session works, needs the user, finishes or ends, under the same rules as the Claude Code hook. The pane is recorded only if Codex itself runs in the terminal, not in its shared background server. Built from the documentation and source of Codex 0.179.0, a live session still has to be tried. Codex documents no way to draw in its interface, so its sessions show up in the pet elsewhere. |
| 8 | A strip beside sessions in Rex (implemented) and cmux (planned) | After `buddy strip on`, `buddy watch` [opens by itself](agent-integration.md#the-strip) in a small pane beside agent sessions, at most once per window, and closes with them. It never takes the focus. A strip the user closes stays away from that window. |
| 9 | Consented install and removal for Claude Code (implemented) and Codex (planned) | [`buddy connect claude`](agent-integration.md#set-it-up) previews the hook entries, asks before writing, preserves existing settings and can be repeated safely. `buddy disconnect claude` removes only its own entries. Codex follows with the same criteria. Document supported versions and host-specific limits. |
| 10 | Hatch and identity | Hatch a named Buddy with `--species` accepting `glint`, `sprout`, `ripple`, `ember` or `pebble` (default `sprout`). Reject unknown species before writing. `buddy status` in another process reports the same identity. A second hatch preserves existing data. A second device can adopt the same Buddy. |
| 11 | The beach as a journal, and the remaining poses | Sandcastles and shells show past work, derived from the logs. A visible working state separates several busy sessions from none, and a napping pose shows that nothing is happening. The beach follows the real time of day. Small panes stay quiet. |
| 12 | Release | Test a clean install and upgrade on each declared platform. Publish installation, recovery and integration instructions alongside tested binaries. |

## After v0.1

These stages keep their existing specifications. Their order is fixed, their details are not.

| Stage | Deliverable | Acceptance criteria |
| --- | --- | --- |
| Progression | [XP and mastery](progression.md) | A fixture completion updates XP and mastery once across concurrent retries and across devices. An interrupted write leaves no partial award. |
| Skills | First [useful skill](skills.md) | Prefer structured test-failure extraction over `git-summary`. Benchmark direct agent use against delegated execution before claiming savings. A failed run returns a clear error with no award. |
| MCP | [Typed access](agent-integration.md#mcp-and-workspace-grants) to the same skill | Invoke it through stdio MCP and CLI with equal results. Test absent and revoked grants, a sibling path and a symlink escape. Verify denial before inspection with zero XP, a single award per execution and no terminal output on the protocol stream. |

Later still, each after its own design review:

- External tools and downstream MCP workflows with enforceable permissions. Add a scheduler only when a skill needs to outlive its caller.
- Optional model-backed skills.

## Decisions still open

Playtest species artwork, the wave and the XP curve. Decide whether `buddy watch` should show a pet of your own too. Define supported OS and host versions from integration tests. Settle the [open questions about sync](sync.md#open-questions), first how long "needs you" takes between real devices.
