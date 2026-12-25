# Buddy

Buddy is a triage tool for people who run several coding agents at once, and it happens to be a pet. It lives inside Claude Code, or in a pane of its own, and shows you which Claude Code or Codex session is waiting for you.

**Early stage.** Buddy works with Claude Code and Codex. Sync between devices is new. `buddy connect` adds the hooks for both.

## What works today

- `buddy hook claude` records when a Claude Code session works, needs you, finishes or ends. It stores no prompts, messages, tool input or full paths.
- `buddy connect claude` and `buddy connect codex` add the hooks to the settings of Claude Code and Codex after they showed them and asked. `buddy disconnect` removes them. No live session of Claude Code has run entries written this way yet.
- `buddy hook codex` does the same for Codex sessions. Tried live with Codex CLI 0.180.0 on macOS.
- `buddy watch` shows your Buddy on the beach. It waves while a session needs you and naps when nothing has happened for 10 minutes. Each session that needs you or has finished sends a message in a bottle. Each one that works is a boat out at sea. The beach has the [time of day](docs/architecture.md#time-of-day) of your device, with dawn, dusk and a night with stars. In panes from 80 columns and 24 rows, a sandcastle grows with the turns that finish today, and [shells](docs/architecture.md#the-journal) lie there for the seven days before, with a starfish for a big day.
- `buddy hatch [NAME] --species ember` gives your Buddy its name and species, once. Your other devices get the same Buddy [when they sync](docs/decisions/011-identity-from-the-event-logs.md).
- `buddy rename NAME` gives it another name, on all of them.
- `buddy status` prints who your Buddy is, where it hatched and its level. `buddy watch` and the pet inside Claude Code show [your own pet](#your-own-pet) if there is exactly one, else its species, unless you choose something else. The mod also shows its name.
- `buddy level` prints the level of your Buddy. It earns [XP](docs/progression.md) when an agent finishes a turn, when you answer one that waits and when you open a bottle. `buddy watch` and the pet inside Claude Code show it too, and tell when it rises.
- `buddy device-name` prints the name of this device in a bottle's text, and `buddy device-name <NAME>` sets it. Buddy never records the host name.
- Buddy exchanges events with your other devices through a private git repository. Set it up once with `buddy sync git <URL>`, then it syncs by itself. Tried with a private repository on GitHub and two Macs.
- A mod shows the same pet inside Claude Code, above the prompt or in a side pane, with a line for each bottle.
- In Rex and cmux, `buddy strip on` opens the pet by itself in a small pane below your agent sessions. Tried once in a live Rex 1.0.1 and in a live cmux 0.65.2. How it looks at its real size has not been judged yet.
- In `buddy watch`, press Enter to open the most urgent bottle, and `q` to leave. That is the session that has waited longest for you, else the one that finished last. Inside Claude Code, `/pet-open` or the button beside the pet does the same. If the session runs in Rex, tmux or cmux on this device, it also takes you to its pane. [By default, cmux only lets its own terminals do this](docs/agent-integration.md#jump-to-the-pane). For a Codex session, that is usually the pane of [the one Codex in its folder](docs/agent-integration.md#the-pane-of-a-codex-session). With two in one folder, only the text appears.

## Try it

You need a Rust toolchain and a truecolor terminal.

```sh
cargo install --path .
buddy connect claude
buddy watch
```

`buddy connect claude` shows the hook entries and asks before it writes them. All other settings stay, and the previous file is kept as a backup. Read more about [what it changes](docs/agent-integration.md#set-it-up), or [add the entries by hand](docs/agent-integration.md#by-hand). `buddy disconnect claude` removes them. Sessions that are already open may need a restart.

For Codex, run `buddy connect codex`. At its next start, Codex asks you to review and trust the entries ("Hooks need review"), or open `/hooks`. Codex skips them until you do, and Buddy cannot do it for you. Read more about [the Codex hooks](docs/agent-integration.md#add-the-codex-hooks).

To see a bottle without any hooks, send a payload yourself. Sent from Rex, tmux or cmux, its bottle leads back to the pane you sent it from. This uses a separate data directory:

```sh
export BUDDY_HOME="$(mktemp -d)"
echo '{"hook_event_name":"Notification","notification_type":"permission_prompt","session_id":"demo","cwd":"/tmp/demo"}' | buddy hook claude
buddy watch
```

### Platforms

| System | State |
| --- | --- |
| macOS | In daily use, and tested in CI |
| Linux | Tested in CI on Ubuntu, with stand-ins for Rex, tmux and cmux. Not yet tried in a live terminal, Rex or cmux. |
| Windows | Not supported yet. It compiles, and CI tests the hook, the event log, the level, sync and the entries for Claude Code, which need Git Bash. Read about [what is missing](docs/architecture.md#windows). |

### Inside Claude Code

With the binary installed and the hooks in place, type this at the prompt of a Claude Code session in the terminal:

```text
/plugin install buddy --marketplace JinyangWang27/buddy
```

The repository is private, so this needs read access to it and a git credential for github.com on your machine. From a checkout, `claude --plugin-dir claude-mod` works without installing. Later changes arrive only when you [update the mod](docs/agent-integration.md#inside-claude-code).

The pet appears above the prompt. `/pet-open` opens the most urgent bottle and goes to its session. `/pet` opens the pet in a side pane, and `/pet-band` hides or shows the one above the prompt. `/pet-picture` hides or shows only its picture there in terminals, and the line of text stays. Read more about [what the mod shows and reads](docs/agent-integration.md#inside-claude-code).

### Species and sizes

There are five species: `glint` (metal), `sprout` (wood), `ripple` (water), `ember` (fire) and `pebble` (earth). Preview one with `buddy watch --species ember`, or choose one for Claude Code in `/config`. Without a choice, both show [your own pet](#your-own-pet) if there is exactly one, else the species of the Buddy you hatched, or `sprout` before that. Small panes show a quiet strip. Panes of at least 80×24 show the full beach. In a pipe, `buddy watch` prints one line per unopened bottle.

### A strip beside your sessions

Codex cannot show a pet itself. In Rex and cmux, `buddy watch` can open by itself below a session instead:

```sh
buddy strip on
```

Each window of Rex and each workspace of cmux gets at most one strip. It never takes the focus and closes when the last session in its window ends. If you close it yourself, that window stays without one until you run `buddy strip on` again. `buddy strip off` turns it off. Read more about [when it opens and its limits](docs/agent-integration.md#the-strip).

### Your own pet

Buddy can show a pet you already have, such as one made in ChatGPT or Codex. Put it into a folder of its own in Buddy's data directory, on macOS `~/Library/Application Support/buddy/pets/my-pet/`, with two files:

- The sprite sheet, for example `spritesheet.png`. For a ChatGPT pet, download it from the Pets screen in ChatGPT.
- `pet.json`, which names the sheet: `{ "spritesheetPath": "spritesheet.png" }`. One that came with the pet works as it is.

If it is the only one there, `buddy watch`, the strip and the mod show it the next time they start, unless you chose a species. With several, choose one with `buddy watch --pet my-pet`, and in `/config` with "Your own pet". The strip then shows the species. `buddy status` says which pet is drawn, or why yours is not. Read more about [the layout and what each state shows](docs/agent-integration.md#your-own-pet).

### Sync between devices

Create an empty **private** git repository, then run this on each device:

```sh
buddy sync git git@github.com:you/buddy-events.git
```

After that, it runs by itself. Each event is sent when it is recorded, and an open `buddy watch` or the pet in Claude Code fetches what the other devices recorded every 30 seconds. `buddy sync status` tells when it last worked and why it failed. `buddy sync` syncs at once, and `buddy sync off` forgets the repository.

Keep the repository private. The folder name of each session travels with the log, and so does the name of the device. The host name, full paths and prompts do not. Read more about [what syncs and how](docs/sync.md).

## What comes next

Skills, mastery of them and MCP follow later. None of this exists yet, see the [roadmap](docs/roadmap.md).

## Design guide

- [Roadmap and acceptance criteria](docs/roadmap.md)
- [Architecture](docs/architecture.md) and [domain model](docs/domain-model.md)
- [Claude Code and Codex hooks, mod and planned integrations](docs/agent-integration.md)
- [Sync](docs/sync.md)
- [Progression](docs/progression.md), and [skill execution](docs/skills.md), which is planned
- [Contributing](CONTRIBUTING.md) and [agent instructions](AGENTS.md)

Released under the [MIT license](LICENSE).
