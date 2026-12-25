# Coding agent integration

`buddy hook claude`, `buddy hook codex`, [`buddy connect`](#set-it-up), `buddy open`, the [jump to a session's pane](#jump-to-the-pane), the [strip](#the-strip) in Rex and cmux and the [pet inside Claude Code](#inside-claude-code) are implemented. Everything under [Planned](#planned) is not.

## Claude Code hook

Claude Code runs `buddy hook claude` and passes one JSON payload on stdin. Buddy appends at most one event to this device's log. The names below were checked against the [hooks reference](https://code.claude.com/docs/en/hooks) in December 2026.

| Hook event | Recorded as | Notes |
| --- | --- | --- |
| `UserPromptSubmit` | `working` | |
| `PostToolUse` | `working` | Only when the session's state changes or its last `working` event is a minute old |
| `PostToolUseFailure` | `working` | Same rule. A failed tool does not fire `PostToolUse`, so an approved command that fails would otherwise keep the Buddy waving. |
| `Notification` | `needs_you` | Only for `permission_prompt`, `elicitation_dialog` and `elicitation_url_dialog` |
| `Stop` | `finished` | |
| `SessionEnd` | `ended` | |

Everything else is ignored.

The hook never writes to stdout, because Claude Code adds the stdout of some hooks to the conversation. It always exits 0, also for malformed input, an unknown host or an unwritable data directory, because exit code 2 blocks some actions. Diagnostics go to stderr.

If [sync](sync.md#syncing-by-itself) is set up, the hook also starts a sync in the background after it recorded an event. It does not wait for it and says nothing about it. The background process holds none of the hook's pipes and has no terminal. If the [strip](#the-strip) is on, the hook starts another such process that may open one. Without both, the hook starts nothing. The same goes for the [Codex hook](#codex-hook).

### Set it up

Install the binary with `cargo install --path .`, then run:

```sh
buddy connect claude
```

It shows the file and each entry it would add or change, and asks before it writes. The default answer is no. Running it again is safe. If nothing would change, it says so and asks nothing. `buddy disconnect claude` removes the entries in the same way.

| Option | Effect |
| --- | --- |
| `--yes` | Agrees in advance, for scripts. Without it and without a terminal, both commands show the changes, write nothing and fail. |
| `--file PATH` | Changes this file instead, for example `.claude/settings.json` of a project. |

Without `--file`, it is `settings.json` in `CLAUDE_CONFIG_DIR`, or in `~/.claude` if that is not set. Every Claude Code config directory needs its own entries, unless they share the file through a link.

**The entries** are those [below](#by-hand), with a longer command: the full path of the `buddy` that you ran, and an end that keeps a missing binary from disturbing a session.

```sh
/Users/you/.cargo/bin/buddy hook claude 2>/dev/null || true
```

That end also hides Buddy's diagnostics. The path is the one the binary was started by. On macOS, a symbolic link in it stays. On Linux, the system resolves it, so after an update that moves the binary, run `buddy connect claude` again. A path with special characters is quoted.

On Windows, which is [not supported yet](architecture.md#windows), the entry needs Git Bash, and the program may be called `buddy.exe`.

**What counts as Buddy's own.** A hook of type `command`, on any event, whose command only runs a program with the file name `buddy` and exactly the arguments `hook claude`. It may end with `2>/dev/null || true`, written just like that. A path, quotes and variables such as `$HOME` in it are fine. Any other command around it, another redirection or a variable set in front makes it someone else's. Buddy leaves those alone and does not count them, so remove them first if they run Buddy. For the same reason, a binary under another name refuses to connect.

- If one of Buddy's own entries has another command than the one above, `connect` changes the command in place. Its matcher, timeout and other fields stay.
- `connect` adds an entry only to events that have none of Buddy's.
- `disconnect` removes all of Buddy's own. It also removes a group, an event or the `hooks` object that this leaves empty. What was empty before stays. A file that `connect` created stays as `{}`.

**What happens to the file**

- All other settings and hooks stay, in their order. The file is written anew with one item per line, so short lists on one line are spread out. The preview says so. The indentation and the last line break stay as they were. Windows line breaks become plain ones, and characters written as `\u` codes may be written as themselves. Integers beyond 64 bits lose digits.
- A file that is not valid JSON, for example one with comments, or whose `hooks` are laid out in another way, is refused and not touched. So is one in which a key appears twice in the same object, at any depth, because only one of the two would stay.
- If the path is a symbolic link, the file it leads to changes and the link stays. The preview shows both. A link to a missing file is refused.
- The file is replaced as a whole and keeps its permissions. The previous content goes to `settings.json.buddy-backup` beside the real file. There is one backup, so the next change replaces it.
- If the file changes while the question is open, or its path then leads to another file, nothing is written.

Sessions that are already open may need a restart, or `/hooks` opened once, before they use the change.

**Not tested:** no live Claude Code session has run entries written by `connect` yet, and what open sessions do after a change has not been checked. Tests run the real binary on temporary directories, and one entry through `sh`.

#### By hand

You can also merge this into the settings file yourself. `buddy connect claude` recognizes these entries later.

```json
{
  "hooks": {
    "UserPromptSubmit": [
      { "hooks": [{ "type": "command", "command": "buddy hook claude", "timeout": 5 }] }
    ],
    "PostToolUse": [
      { "hooks": [{ "type": "command", "command": "buddy hook claude", "timeout": 5 }] }
    ],
    "PostToolUseFailure": [
      { "hooks": [{ "type": "command", "command": "buddy hook claude", "timeout": 5 }] }
    ],
    "Notification": [
      {
        "matcher": "permission_prompt|elicitation_dialog|elicitation_url_dialog",
        "hooks": [{ "type": "command", "command": "buddy hook claude", "timeout": 5 }]
      }
    ],
    "Stop": [
      { "hooks": [{ "type": "command", "command": "buddy hook claude", "timeout": 5 }] }
    ],
    "SessionEnd": [
      { "hooks": [{ "type": "command", "command": "buddy hook claude" }] }
    ]
  }
}
```

Use the full path to the binary if `buddy` is not on the `PATH` that Claude Code sees. Do not set `async`. Background hooks can finish out of order, and Buddy relies on the order of a session's events. `SessionEnd` keeps its default limit of 1.5 seconds. To remove Buddy, delete these entries or run `buddy disconnect claude`.

### What is stored

Each event holds the [fields in the domain model](domain-model.md#events) and nothing else. Of the payload, Buddy uses `hook_event_name`, `session_id`, `notification_type` and the last part of `cwd`.

Never stored: the host name, the full path, prompts, notification text, assistant messages, tool names, tool input and output, and the transcript path. A bottle's text is composed from its kind, host, project and device name. For events of this device, that is always the [current name](sync.md#labels).

### Several sessions

- Sessions are keyed by device, host and host session ID, and tracked independently. Two sessions in the same directory are two sessions with the same text. On their own device, the [jump](#jump-to-the-pane) tells them apart. On other devices, and without a known pane, nothing does yet.
- Hooks from several sessions may run at once. Their lines do not interleave.
- Each session has at most one bottle, for its latest news.
- The Buddy waves while any session needs the user. Opening a bottle does not stop the waving, the session has to move on.
- Enter in `buddy watch` opens needs-you bottles first, the longest wait before the others, and then finished ones, the latest first. Every list and [`buddy open`](#open-from-a-program) follow the [same rule](domain-model.md#state).
- With every bottle opened, Enter shows the session that has waited longest again. Pressed while its text is on screen, it moves on to the next one that waits. This records nothing.

### Subagents

The hooks reference says that a subagent's tool calls fire the same `PostToolUse` hooks as the main conversation, with an added `agent_id`. Its examples show the parent's `session_id`, but it does not state this in words, and it has not been tested with a live session. Buddy ignores `agent_id`, so this activity counts as work of the parent session.

- `SubagentStop` is not mapped. A subagent that finishes leaves no bottle.
- While one subagent waits for permission, a tool call finished by another clears the waving too early. Parallel tool calls in the main conversation can do the same.
- A background subagent that calls a tool after `Stop` removes the finished bottle and marks the session as working. The reference says that its report starts a new turn in the parent session, which should then end with another `Stop`.

### Jump to the pane

With each event it records, the hook also notes the terminal pane it runs in. It reads these environment variables and no others for this:

| Terminal | `TERM_PROGRAM` | Variables | Recorded |
| --- | --- | --- | --- |
| tmux | `tmux` | `TMUX_PANE`, `TMUX` | Pane ID and socket path |
| Rex | `rex` | `REX_BLOCK`, `REX_SERVER` | Block ID and server address |
| cmux | `ghostty` | `CMUX_SURFACE_ID`, `CMUX_SOCKET_PATH` | Surface ID and socket path, if there is one |

**Only the innermost terminal counts.** A program started from a terminal inherits its variables, also if it is a terminal or an editor itself. cmux started from a Rex pane hands `REX_BLOCK` to all its tabs. But each terminal sets `TERM_PROGRAM` anew. So the variables of a terminal count only if `TERM_PROGRAM` has exactly the value in its row. With any other value, such as `vscode`, `zed`, `Apple_Terminal` or `iTerm.app`, no pane is recorded, whatever else is set. cmux says `ghostty` because it draws with Ghostty. A window of Ghostty itself has no `CMUX_SURFACE_ID` and records nothing.

- tmux inside Rex or cmux says `tmux`, so the tmux pane is recorded. Without a valid `TMUX_PANE`, nothing is.
- If `TERM_PROGRAM` is not set, the first terminal in the table whose first variable is set counts. Set to an empty value or to something that is not text, it names no terminal in the table, and no pane is recorded. tmux usually runs inside another terminal, and a Rex server started from a cmux terminal keeps the variables of cmux.
- If the values of the terminal that counts do not have the expected shape, no other one is tried, because it would be the wrong pane.

Elsewhere, or when a value does not have the expected shape, nothing is recorded and an older entry of the session is removed. A pane that cannot be recorded never costs the event. Codex sessions have [a condition of their own](#the-pane-of-a-codex-session).

The record is `panes.json` in the [data directory](architecture.md#data-directory), outside `events/`, and **never syncs**. It keeps the 200 sessions with the latest events. A pane that was [found by the folder of a Codex session](#the-pane-of-a-codex-session) has the field `inferred`. Older versions ignore it and use the pane like any other. If an older hook rewrites the file, the field is gone until the session's next event. While a hook looks for the pane of a Codex session, the session's entry holds only an ID named `search`. Older versions skip that entry. It stays only if the hook was stopped, and never takes the place of a pane.

Opening a bottle looks up its host and session ID there, but only if the bottle's device is this one. Files in `events/` may come from other devices, so nothing in them becomes a command, an argument or a path. They can only select a pane this device recorded itself. Its shape is checked again before use, and the commands run without a shell:

```sh
tmux -S SOCKET switch-client -t PANE

rex -S SERVER --autostart=false focus -s BLOCK BLOCK
rex -S SERVER --autostart=false session inspect BLOCK --json
rex -S SERVER --autostart=false do session.select session_id=SESSION

cmux --socket SOCKET focus-panel --panel SURFACE
```

`rex focus` moves the focus within the session that holds the block. The other two bring that session to the front of the app. `SESSION` is the ID that the second command returns.

A surface is a tab in a pane of cmux, which `focus-panel` calls a panel. This one command also selects its workspace and brings the app to the front. By the source of cmux, that includes the right window. `SURFACE` is a UUID. By the documentation of cmux, it stays the same when the surface moves to another pane, workspace or window. It changes when cmux is quit and opened again. Short names like `surface:4` are never recorded. Without a recorded socket, `--socket` is left out and cmux looks for its default one.

Their output is discarded and they are stopped after five seconds. If the program is missing or fails, only the text appears. In `buddy watch` they run in the background. Pressing Enter for another session, or when it shows that nothing is waiting, stops a jump that is still running, and so does leaving the view, also by a signal or by closing its pane. Enter that only dismisses the text of the last bottle leaves its jump alone, because the user asked for it. If the bottle cannot be opened, the error appears and no jump follows.

The commands follow the help text of Rex 1.0.1 and cmux 0.65.2 and the tmux manual. For cmux, its public documentation and source at that version were read too. Tests run the commands against stubs. Those of Rex and tmux have not been tried with a real terminal yet.

Tried by hand in a live cmux 0.65.2:

- The hook recorded the surface and the socket of an interactive Claude Code session.
- With "Automation mode", the command above, run from a Rex pane, selected the workspace of the surface and brought cmux to the front.
- With the default mode, the same command from outside cmux was refused.
- For a surface that no longer exists, the command failed with exit code 1.

Not tried in cmux: a surface in another window or in a minimized one, a surface that was moved, password mode, `cmux claude-teams` and `cmux ssh`.

- `tmux` must be on the `PATH` of `buddy watch`, or of Claude Code for the mod.
- For Rex, Buddy runs `rex` from the `PATH`, else the one below your home directory that Rex keeps there: on macOS `~/Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/Rex Server.app/Contents/MacOS/rex`, elsewhere `~/.local/bin/rex`, where [its install script](https://www.superlogical.com/rex/docs/linux/installation) puts it with `--user`. On macOS, Rex puts its command on the `PATH` of its own terminals only. Buddy does not use `REX_BIN_DIR`, and no recorded pane decides which program runs. A file on the `PATH` counts only if you may start it, and the one below the home directory only if that directory is an absolute path.
- Rex refuses `session.select` unless Remote Control is on in the app's settings. It is off by default. It also needs exactly one connected app, or `REX_CLIENT` to name one. Otherwise the pane has the focus in its session, but the app may keep showing another session.
- tmux can only switch a terminal that is attached to the same server. With several attached, tmux chooses one. If tmux runs inside Rex, the Rex pane around it does not get the focus.
- For cmux, Buddy runs `cmux` from the `PATH`, else `/Applications/cmux.app/Contents/Resources/bin/cmux`. cmux puts its command on the `PATH` of its own terminals only.
- **By default, cmux only accepts commands from processes started in its own terminals.** Others get `Access denied - only processes started inside cmux can connect`, so a jump from `buddy watch` in Rex fails. To allow it, choose "Automation mode" for the Socket Control Mode under Settings > Automation in cmux, or set `"automation": {"socketControlMode": "automation"}` in `~/.config/cmux/cmux.json`. Every program of the same macOS user can then control cmux.
- cmux can also ask for a password. Its command takes it from `CMUX_SOCKET_PASSWORD` or from cmux's own settings. Buddy never reads, stores or passes on one as an argument. Without the right one, the jump fails.
- If cmux is not running or the surface is gone, its command fails and only the text appears. Buddy never starts cmux.
- After cmux was quit and opened again, its restored tabs have new surface IDs. The jump to a session fails until its next event records the new one.
- A Ghostty window started from a cmux terminal inherits `CMUX_SURFACE_ID` and also says `ghostty`. Its sessions are recorded with that cmux surface, which is wrong.
- By its source, `cmux claude-teams` imitates tmux through `TMUX` and `TMUX_PANE` and removes `TERM_PROGRAM`. Such a session is recorded as a tmux pane, and the jump fails.
- In a `cmux ssh` session, the socket is a network address and no pane is recorded.
- A `buddy watch` from before cmux was supported cannot read a record that holds a cmux pane, and then jumps nowhere. Start it again after an update.
- tmux sets `TERM_PROGRAM` since version 3.2. An older one passes on the value of the terminal its server was started from. The pane of that Rex or cmux is then recorded instead of the tmux pane, or none in other terminals.
- Pane IDs of a tmux server start again when it restarts. Until its next event, an old session may then lead to the wrong pane.
- WezTerm, kitty and iTerm are possible later additions.

### Open from a program

`buddy open` does once what Enter does in `buddy watch`. It waits for the jump, writes one JSON object to stdout and ends. The [mod](#open-a-bottle) uses it.

| Option | Meaning |
| --- | --- |
| `--from=ID` | The Claude Code session it is called from. Its own finished bottle is left out, as in [the stream](#the-stream), and one that waits opens without a jump. With every bottle opened, the sessions that wait after it come first. |
| `--after=ID` | The `id` of the last answer. With every bottle opened, the next session that waits follows. While there are bottles, it changes nothing. |

Both take a UUID and nothing else. They are only compared with what the logs hold.

| Field | Meaning |
| --- | --- |
| `v` | Version of the answer, currently 1 |
| `type` | `opened` for a bottle, `waiting` for a session that still waits after its bottle was opened, or `nothing` |
| `lines` | The text from complete to shortest. Not with `nothing`. |
| `jump` | `done`, `failed`, `here` for the calling session, `elsewhere` for another device's, or `unknown` without a known pane. Not with `nothing`. |
| `terminal` | `rex`, `tmux` or `cmux`, only after a jump that is `done` or `failed` |
| `inferred` | `true` if the jump went to the pane of the one Codex process in the session's folder, which [can be the wrong one](#the-pane-of-a-codex-session). Otherwise left out. |
| `id` | The event shown, for `--after`. Left out if it is not a UUID, because events may come from other devices. |
| `working` | Sessions that work, only with `nothing` |

- `failed` means that one of the terminal's commands did not succeed. In Rex, the pane may still have the focus within its session.
- If the bottle cannot be opened, nothing is written to stdout, stderr says why and the exit code is 1. A wrong option gives 2.
- SIGINT, SIGTERM and SIGHUP stop a jump that is still running.
- Two calls at the same moment may both open the same bottle. Both then show it and go to the same pane, and the second `opened` event changes nothing.

### Known limits

- In terminal sessions, `permission_prompt` and the elicitation types arrive only after about six seconds without typing. The half second in the [roadmap](roadmap.md) counts from the event, not from the prompt.
- `idle_prompt` is ignored. It arrives about 60 seconds after Claude finished if nobody typed in that session, so mapping it would turn every finished bottle into a needs-you bottle. Waving means a session is blocked in the middle of its work.
- Interrupting a turn fires neither `Stop` nor a tool event. A needs-you state then lasts until the next prompt, the end of the session or its expiry.
- A turn that ends with an API error fires `StopFailure`, which is not mapped. The session looks busy until it goes stale.
- `cwd` follows the session. After Claude changes directory, the project label does too.

## Codex hook

Codex runs `buddy hook codex` in the same way, and the same rules hold: at most one event per payload, nothing on stdout, always exit 0. Its sessions appear among the bottles as `codex · project · device`. Codex has no way to draw in its own interface, so nothing is shown there. The [strip](#the-strip) shows the pet beside it.

The events and fields follow the [Codex hooks page](https://learn.chatgpt.com/docs/hooks), read in December 2026, and the source of Codex 0.179.0. In the source of 0.180.0, nothing about hooks that Buddy relies on is different. **Tried live** with Codex CLI 0.180.0 on macOS on 2026-12-24: after the hooks were trusted, `working`, `finished` and, a minute after `/quit`, `ended` were recorded. The other events have not been seen live yet. A session in the shared server got the right pane in Rex, marked as inferred. `buddy open` selected its tab, but answered `failed`, because Remote Control was off and Rex refused [the last step](#jump-to-the-pane), as for any Rex pane. [The strip](#known-limits-of-the-strip) did not open by itself then, because `rex` was not found.

| Hook event | Recorded as | Notes |
| --- | --- | --- |
| `UserPromptSubmit` | `working` | |
| `PostToolUse` | `working` | Under the same rule as for Claude Code. Shell commands that fail fire it too. |
| `PermissionRequest` | `needs_you` | Fires right before Codex asks for approval |
| `PreToolUse` | `needs_you` | Only for the tool `request_user_input`, with which Codex asks a question and waits. The name comes from the source, the page does not list it. |
| `Stop` | `finished` | |
| `Interrupt` | `ended` | The user stopped the turn. The session neither works nor waits, and there is nothing to read. The next prompt sets it to work again. |
| `SessionEnd` | `ended` | |

Everything else is ignored, also `SubagentStop`. The `notify` setting of Codex is not used, because it only reports the end of a turn.

**Buddy never decides anything.** A hook on `PermissionRequest` or `PreToolUse` could approve or deny through its stdout, or deny with exit code 2. By the page, a hook that exits 0 without output succeeds and Codex continues, and a request that no hook decides goes to the normal approval prompt. The source of 0.179.0 treats empty output with exit 0 as no decision for all seven events.

### Add the Codex hooks

```sh
buddy connect codex
```

It works like [`buddy connect claude`](#set-it-up), with the same options, the same question and the same care for the file. `buddy disconnect codex` removes the entries. What differs:

- The file is `hooks.json` in `CODEX_HOME`, or in `~/.codex` if that is not set. The backup is `hooks.json.buddy-backup`.
- Buddy's own entries have the arguments `hook codex`.
- You have to trust the entries in Codex, see below.

**Trust.** Codex runs a hook only after you have reviewed and trusted it. At its next start, Codex asks with "Hooks need review". Choose "Review hooks" to look at them first, or "Trust all and continue", which also trusts new hooks of others. With "Continue without trusting" they do not run. You can also open `/hooks` at any time. **Buddy cannot do this for you and never records trust.** It never opens `config.toml`, where Codex keeps it. So it cannot see whether you trusted the entries, and `connect` reminds you of `/hooks` also when they are all there already.

- By the source of 0.179.0, Codex stores a hash of each trusted hook under the path of its file, its event and its place in the list. The hash covers the command, so an entry that `connect` changes, for example to another path, has to be trusted again. The preview says so before the question.
- `connect` adds its entries at the end of an event's list, so hooks of others keep their place and their trust.
- `disconnect` closes the gap that its entries leave. If a hook of someone else comes after one of them, it moves up, and Codex may skip it until you trust it again. The preview names the events.
- Trust for removed entries stays in `config.toml`. If the same entries come back to the same place, Codex still trusts them.

**What Buddy does not look at.** Codex also reads hooks from `[hooks]` in `config.toml`, from trusted projects, from plugins and from the system. The [hooks page](https://learn.chatgpt.com/docs/hooks) lists `hooks.json` first. If you put Buddy's entries into `config.toml` yourself, remove them there before you connect, or each event runs the hook twice. Codex loads both files and warns at startup if both hold hooks. It ignores all of `hooks.json` if it has a top-level key other than `hooks` and `description`. Buddy does not check that.

By the source, Codex runs hooks with your `$SHELL`. The end of the command needs one that understands `2>/dev/null || true`, as `sh`, `bash` and `zsh` do. For another shell, add the entries by hand.

Entries like these have run in a live session after they were trusted. Neither page nor tests tell when open sessions notice a change, so restart them.

#### Codex hooks by hand

You can also merge this into the file yourself. `buddy connect codex` recognizes these entries later.

```json
{
  "hooks": {
    "UserPromptSubmit": [
      { "hooks": [{ "type": "command", "command": "buddy hook codex", "timeout": 5 }] }
    ],
    "PostToolUse": [
      { "hooks": [{ "type": "command", "command": "buddy hook codex", "timeout": 5 }] }
    ],
    "PermissionRequest": [
      { "hooks": [{ "type": "command", "command": "buddy hook codex", "timeout": 5 }] }
    ],
    "PreToolUse": [
      {
        "matcher": "^request_user_input$",
        "hooks": [{ "type": "command", "command": "buddy hook codex", "timeout": 5 }]
      }
    ],
    "Stop": [
      { "hooks": [{ "type": "command", "command": "buddy hook codex", "timeout": 5 }] }
    ],
    "Interrupt": [
      { "hooks": [{ "type": "command", "command": "buddy hook codex", "timeout": 3 }] }
    ],
    "SessionEnd": [
      { "hooks": [{ "type": "command", "command": "buddy hook codex", "timeout": 3 }] }
    ]
  }
}
```

Then [trust them](#add-the-codex-hooks) when Codex asks, or in `/hooks`. Codex skips them until then, and again after every change to an entry. `Interrupt` and `SessionEnd` allow three seconds at most. As with Claude Code, do not set `async`, and use the full path if Codex does not find `buddy`. To remove Buddy, delete these entries or run `buddy disconnect codex`.

Of the payload, Buddy uses `hook_event_name`, `session_id`, `tool_name` and the last part of `cwd`. It only compares `tool_name` and does not store it.

### The pane of a Codex session

By default, interactive Codex sessions share a background server, which also runs their hooks. The server keeps the environment of the terminal that started it, so all [variables of the terminal](#jump-to-the-pane), also `TERM_PROGRAM`, may belong to the pane of another session. Codex users have reported this in [48500](https://github.com/openai/codex/issues/48500) and [67297](https://github.com/openai/codex/issues/67297). A jump to the wrong session is worse than none.

So the hook asks `ps` whether the process that started it has a terminal. If it has, Codex runs in a process of its own and the hook's variables count as they do for Claude Code. That is so for `codex exec` in a terminal and for `codex --no-daemon`, or for every session with `daemon_auto_start = false` under `[features]` in `config.toml`.

The server has no terminal, and nothing in the payload leads to one. **Then the pane is that of the one Codex process in the session's folder.** Buddy looks at your own processes that are called `codex`, have a terminal and are not the server. If exactly one of them has the `cwd` of the payload as its working directory, its pane is recorded and marked as `inferred`. The strip and the jump use it like any other. `buddy open` then says `"inferred": true`.

With none or several in the folder, or with anything in doubt, for example a Codex process whose folder cannot be resolved, no pane is recorded, and opening the bottle only shows the text. This is what to expect:

- **Two sessions in one folder get no pane**, neither of them, from the next event on. A session keeps the pane it already has until its own next event.
- With `codex -C DIR`, or if the session changes its folder, the process stays in the folder it was started in. So no pane is found, or that of another session which runs alone in that folder.
- **The pane is wrong** for a session without a terminal, for example of the ChatGPT desktop app, if one other Codex runs in a terminal in the same folder. The same goes for a session whose terminal was closed while it still worked.
- With `codex --no-daemon` in every session, nothing is guessed.

How Buddy looks:

- On macOS it runs `ps` and `lsof`, on Linux `ps`, and it reads `/proc`. On other systems no pane is found.
- Of the environment of the one process that was found, only the variables in [this table](#jump-to-the-pane), `TERM_PROGRAM` and, for the strip, `CMUX_WORKSPACE_ID` are taken. Everything else is dropped at once. It is never stored, logged or shown.
- `ps` on macOS writes the arguments and the environment into one line, joined by spaces. Buddy takes off the arguments, which it asks for separately. A variable counts only if its name starts exactly one word, and its value ends before the next word that looks like `NAME=`. If a name occurs twice, if another word with a `=` follows the value, or if the value holds a backslash, which `ps` uses for characters it cannot show, there is no pane.
- **A text in another variable can pass for a pane on macOS.** `ps` does not show where a value ends. With `NOTE=use TMUX_PANE=%3 TMUX=/tmp/default,7,0`, Buddy takes the last two for variables. This needs three things at once: the Codex process has none of the real variables for that terminal, its `TERM_PROGRAM` is not set or names that terminal, and the value of some other variable contains such a text after a space. The jump and the strip then go to the pane that the text names.
- For the same reason, a socket path that contains a space and then something like `b=` is cut short on macOS. The jump then fails.
- The server is the process whose first argument is `app-server`, alone or followed by an option. If other words follow, it may be a prompt that begins with that word, since `ps` on macOS does not show where an argument ends. Then, and if the word stands anywhere else, that process is in doubt and no pane is recorded.
- With more than eight Codex processes in terminals, none is looked at.
- **The event is written first and never waits for this**, also if Codex has a terminal of its own. So if the session ends while the hook still looks, the end is the later event and the session stays ended. Before the event, an older pane of the session is removed. Finding the pane usually takes about 0.15 seconds. A view that opens the bottle in between shows only the text, never the older pane. The search is left out when the session ends.
- **After one second, the hook goes on without a pane**, whatever the search is waiting for, for example a folder on a network drive that does not answer. The search runs on a thread that only reads, and ends with the hook.
- **A later hook of the same session wins.** Each hook puts an ID on record before it asks `ps` anything, also if Codex has a terminal of its own. The pane it finds counts only if that ID is still there and the session has not ended. So a slow hook cannot bring back the pane of a session that has ended or moved meanwhile, and opens no strip for it. A search without a result removes its own ID and nothing else.

### Known limits of Codex

- `PermissionRequest` fires before Codex decides who reviews the request. With automatic review, or in `codex exec`, which rejects requests by itself, the Buddy waves although nobody is asked. The next tool call or the end of the turn clears it. The payload does not tell these cases apart.
- After an approval, the Buddy waves until the tool has finished. After a refusal, it waves until the next tool call or the end of the turn.
- Questions of MCP servers (elicitations) fire no hook.
- A turn that ends with an error fires no `Stop`, so the session looks busy until it goes stale.
- A `Stop` hook of someone else can make Codex continue. The finished bottle then appears early and goes away with the next tool call.
- Tool calls and permission requests of subagents carry the session ID of their parent and count as its own, with the [same consequences](#subagents) as in Claude Code.
- In the shared server, `SessionEnd` fires about 60 seconds after nobody has the session open and it is idle. So the session shows as ended about a minute after `/quit`, or later if a turn was still running.
- By the source, a resumed session keeps its ID. A fork gets a new one and is another session.
- The ChatGPT desktop app reviews and runs the same hooks, so its Codex sessions should appear too, without a pane or with [the wrong one](#the-pane-of-a-codex-session).

## The strip

`buddy watch` can open by itself in a small pane below an agent session, for agents that cannot draw a pet themselves, such as Codex. This works in Rex and in cmux. What a window is in Rex is a workspace in cmux: the panes one sees together. [Decision 009](decisions/009-strip-beside-sessions.md) explains the design.

| Command | Effect |
| --- | --- |
| `buddy strip on` | Opens strips on this device from now on. Forgets which ones you closed. |
| `buddy strip off` | Opens none. Those that are open close within seconds. |
| `buddy strip` or `buddy strip status` | Prints whether strips are on |

It is off until you turn it on. The hooks have to be in place, for [Claude Code](#set-it-up) or [Codex](#add-the-codex-hooks). Sessions of both open a strip, also if the mod already shows the pet inside Claude Code.

**It opens** when a hook records an event of a session in a Rex pane or a cmux surface, unless the event is the end of the session. Each window or workspace gets at most one, below the session that came first. It asks for 8 rows, but takes at most 40 percent of the pane. In cmux, it opens with half of the pane and [shrinks](#the-height-in-cmux) once it runs and is on screen. The focus stays where it is. The strip shows [your own pet](#your-own-pet) if there is exactly one, else the species of the hatched Buddy. It has no option to choose. Sessions that work are [boats at sea](architecture.md#boats), those of Codex too. In the strip, the keys work as in any `buddy watch`, and it goes to another pane only when you press Enter in it.

**It closes** by itself about ten seconds after the last session in its window ended, its pane closed or moved away, or it recorded nothing for 12 hours. The strip looks every three seconds. If the terminal does not answer, the strip stays. It also stays while it cannot write down that it is leaving, for a minute at most.

**If you close it**, with `q` or like any other pane, that window or workspace gets none again until `buddy strip on`. This also holds in the ten seconds after the last session ended. Buddy notices it at the next event, when a strip is gone that had not decided to leave. So one that crashed or was killed counts as closed by you too.

The hook only starts a process in the background and does not wait for it. That process runs the commands of the terminal, without a shell and for five seconds at most in total.

In Rex, the strip repeats the first two to look at its window.

```sh
rex -S SERVER --autostart=false block inspect -s BLOCK BLOCK --json
rex -S SERVER --autostart=false block ls -s BLOCK -w WINDOW --json
rex -S SERVER --autostart=false block call -s BLOCK -b BLOCK size
rex -S SERVER --autostart=false split -s BLOCK -b BLOCK --split=below --focus=false --shell=none --ratio=PERCENT "--label=buddy strip" --env BUDDY_HOME=DIR --env PATH --env SSH_AUTH_SOCK --json -- /path/to/buddy watch --strip
```

In cmux, the strip repeats the first one. `WORKSPACE` is `CMUX_WORKSPACE_ID`, which the process and the strip read from their own environment. The hook gives the process the variables of the recorded pane and removes those of other terminals. It has to be a UUID, like every ID below.

```sh
cmux --socket SOCKET --json --id-format uuids list-panes --workspace WORKSPACE
cmux --socket SOCKET --json --id-format uuids new-split down --workspace WORKSPACE --surface SURFACE --command LINE --focus false
```

cmux types `LINE` into the login shell of the new pane:

```sh
exec /usr/bin/env BUDDY_HOME=DIR /path/to/buddy watch --strip
```

`exec` replaces the shell, so the pane closes when the strip ends, and Buddy needs no command to close it. zsh, bash and fish read the line alike. A path with other characters than letters, digits and a few signs is put in single quotes, as `buddy connect` does. No strip opens if a path holds a backslash or a control character, because fish reads the first differently and the second would be a key, or if the line is longer than 1000 bytes.

In Rex, a strip is recognized by its label or by its block ID in `strips.json`, so you may rename it. In cmux, only the surface ID in `strips.json` tells. What the terminal answers is checked. A list of blocks or panes counts only if every ID in it has the expected shape and the one that was asked about is among them. In cmux, it also has to name the workspace. Otherwise nothing changes until the next event or look. Only an ID with the expected shape becomes an argument.

### The height in cmux

cmux always splits a pane in half. So the strip sets its height itself, after it has looked at its workspace:

```sh
cmux --socket SOCKET resize-pane --pane PANE_ABOVE --workspace WORKSPACE -D --amount POINTS
```

- The list of panes tells the height of the strip in points, and its own terminal tells the rows. That gives the height of a row. The strip keeps nine of them, because the padding takes part of the height, or 40 percent of both panes if that is less. The pane above gets the rest.
- If there is less than one row to give, nothing happens. After it worked once, the strip never does it again, so a height you choose stays.
- While the workspace is not on screen, all heights are 0. The strip then waits until it is.
- If no pane of the same width lies right above, or the command fails, the strip tries again with its next look, three times in all. Then it keeps its height.

### Access to cmux

[By default](#jump-to-the-pane), cmux only accepts commands from processes started in its own terminals. The strip is one. The process that the hook starts was started by one, but has left its terminal. cmux 0.65.2 accepts it, because it inherits `CMUX_SOCKET_CAPABILITY` from the terminal. Tried live: with the default mode, in which a command from a Rex pane was refused, a prompt opened a strip and the strip set its height. So the strip needs no setting in cmux. Should cmux refuse it, no strip opens, nothing is said, and the next event tries again.

### Known limits of the strip

- In cmux, tried in a live 0.65.2 with one Claude Code session:
  - A prompt opened a strip within two seconds, and the focus stayed on the session.
  - In a workspace that was not shown, the strip kept half of the height until the workspace was shown, and then took 158 of 1052 points, which were 8 rows.
  - Further prompts opened no second one.
  - `buddy strip off` closed it, and after `buddy strip on` the next prompt opened a new one at the right height.
  - After `q` in the strip, a prompt opened none, until `buddy strip on`.
  - It left between 12 and 16 seconds after the session ended, and its pane closed.
- Not tried in cmux: two sessions in one workspace, strips in two workspaces, Enter in the strip, a low pane, and how it looks. cmux's own close asks before it closes a pane with a running program, the strip included (`confirmation_required` from the command line).
- After cmux is quit and opened again, a strip does not come back as one. Whether cmux restores its pane with a plain shell has not been tried.
- A surface in cmux keeps the `CMUX_WORKSPACE_ID` it started with. After a session is moved to another workspace, it opens no strip there. A strip that is moved stays open until you close it or run `buddy strip off`.
- If cmux makes the split but answers too late, Buddy knows the strip only once it runs. An event in between can open a second one.
- The line that starts the strip in cmux may end up in the history of your shell.
- A shell that asks something when it starts, or starts another program, may keep the strip in cmux from opening.

- In Rex, tried once in a live 1.0.1, in a tab in the background: a strip opened without taking the focus, a second session in the window opened no second one, it closed 13 seconds after the sessions ended, came back with a new prompt, and closed with `buddy strip off`. A tab in the background has no layout, so how the strip looks at its real size has not been judged. Closing it by hand and a restart of the Rex server have not been tried.
- For a Codex session in the shared background server, the strip opens beside [the one Codex process in its folder](#the-pane-of-a-codex-session). With two in one folder, it opens none and keeps none open.
  - In Rex, tried live with Codex CLI 0.180.0: it did not open by itself, because the server's `PATH` has no `rex`. Started by hand with the same variables, it opened in the right tab. Since then, Buddy also finds [the `rex` below the home directory](#jump-to-the-pane). Tried again with that: a prompt opened the strip in the session's tab within three seconds, `SessionEnd` came about a minute after `/quit`, and the strip left within half a minute after it.
  - In cmux, not tried live. The workspace is the `CMUX_WORKSPACE_ID` of the Codex process that was found. Without one, the pane is recorded for the jump and no strip opens. Buddy does not take `CMUX_SOCKET_CAPABILITY` from that process, because it is a key. So [in the default mode](#access-to-cmux), cmux probably refuses the strip, unless the server was itself started in a terminal of cmux.
- Interrupting a turn in Codex counts as the end of the session. The strip then closes after ten seconds, and the next prompt opens it again.
- An agent that was killed reports no end. The strip stays until its pane closes, or for 12 hours.
- Sessions in tmux inside Rex or cmux open no strip.
- `rex` and `cmux` are found [as for the jump](#jump-to-the-pane), so neither has to be on the `PATH` of the agent.
- While a pane is zoomed, a new strip stays hidden behind it.
- For about three seconds after `buddy strip on`, closing a strip that was already open may not count, and the next event opens it again. Close it once more.
- If Rex restarts and brings back a window under its old ID but without the strip, that counts as closed by you.
- `REX_SERVER` is passed on as for the [jump](#jump-to-the-pane). A server on another machine has not been tried. It would need Buddy at the same path there.

## Inside Claude Code

A mod is a plugin whose code draws in Claude Code's own interface. Buddy's lives in `claude-mod/` and was tested with Claude Code 2.1.357. [Decision 005](decisions/005-pet-inside-claude-code.md) explains the design. It shows what the hooks of [Claude Code](#claude-code-hook) and [Codex](#codex-hook) recorded, so without the hook entries the pet never waves.

Install the binary first, then the mod, at the prompt of a terminal session:

```text
/plugin install buddy --marketplace JinyangWang27/buddy
```

The repository is private. This only works for people who can read it on GitHub, on a machine that already has a git credential for github.com, either an SSH key or `gh auth login` followed by `gh auth setup-git`. The install does not ask for one. Every Claude Code config directory needs its own install. To try a checkout without installing, run `claude --plugin-dir /path/to/buddy/claude-mod`.

The mod has no version number of its own, so every commit to this repository counts as a new version. Claude Code does not fetch it by itself unless you turn on auto-update for the marketplace under `/plugin`. To update by hand:

```sh
claude plugin marketplace update buddy
claude plugin update buddy@buddy
```

**For this private repository, the update by hand failed** when tried on 2026-12-24 (Claude Code 2.1.35x), on a Mac where `git` itself could read the repository over HTTPS: "Fetching the marketplace from GitHub failed on both attempts", with "GitHub didn't say whether this is still the same repository" for HTTPS and a missing host key for SSH. Passing `GH_TOKEN` made no difference. What worked was to remove the marketplace and add it again:

```sh
claude plugin marketplace remove buddy
claude plugin marketplace add JinyangWang27/buddy
claude plugin install buddy@buddy
```

Removing a marketplace uninstalls its plugins and deletes what they saved, here whether the band or its picture is hidden. Buddy's own data is not touched.

Then type `/reload-plugins` in sessions that are open, or start them again. Update the binary too. A newer binary with an older mod works, and so does the other way round, but each then shows only what both know.

| Where | What it shows |
| --- | --- |
| Band above the prompt | The pet and one line per unopened bottle, waiting ones first and in bold, then the latest finished ones. What does not fit is counted as `+2 more`. The finished bottle of the session itself is left out. Without bottles, it says how many sessions wait and work. The [level](#the-level) stands beside the button. |
| Side pane, with `/pet` | The same at double size if there is room, and the level with the XP. Fullscreen terminals from 110 columns dock it beside the chat, others place it above the prompt. |

- `/pet-band` hides the band or shows it again. Later sessions keep the choice, and sessions that already run follow within about three seconds.
- `/pet-picture` hides only the picture above the prompt in terminals, or shows it again, and holds for other sessions in the same way. The band is then the one line of text it also has without room: the name, how many sessions wait, have finished and work, the level and the button. Which sessions these are is no longer listed there, but still in the pane. The desktop app, VS Code, mobile apps and the pane stay as they are. While `/pet-band` hides the whole band, the choice is saved and counts once the band is back.
- The band becomes one line of text when the pet and 12 columns of text beside it do not fit. For a species that is below 8 rows or 34 columns. [Your own pet](#your-own-pet) takes 10 rows if there is room, else 8, and as many columns as its shape needs at that height. Outside fullscreen, that already happens in terminals with fewer than 16 rows. It gives way to Claude Code's surveys.
- VS Code and mobile apps get one line of text.
- The desktop app gets the same line, with [the pet as a picture](#the-desktop-app) to its left. In the pane, a larger one stands above the text.
- The one line of the band starts with the name of the [hatched Buddy](domain-model.md#the-buddy), or `Buddy` without one. A long name is cut to at most 12 columns, and to 5 where the text needs the room. The pane has the whole name as its title, which Claude Code draws only while more than one pane is open.
- Three options in `/config` set the program (`buddy`), the species (`hatched`) and the ID of [your own pet](#your-own-pet) (empty).

**Which pet appears** Your own pet comes first, if the option names one. Then comes the species set in `/config`. With `hatched`, the default, the mod asks for none, and `buddy frames` takes [your own pet if there is exactly one](#your-own-pet), else the species of the hatched Buddy, or `sprout` without one. Before this, the default was `sprout`. Whoever never touched the option now gets the hatched species. Whoever chose one keeps it, also `sprout`, until they set the option to `hatched`.

### The desktop app

The desktop app shows the same pet in the same poses as the terminal, a species or [your own pet](#your-own-pet).

- The picture is up to 6 rows high in the band and up to 12 in the pane, as wide as the pet's shape needs. The sizes are constants in `claude-mod/hooks/cells.ts`.
- The pet never cuts the news in the band. If the news and the button do not fit beside 6 rows, the pet gets 4, and if they still do not fit, it is left out. So in a narrow window it can come and go with the length of the news. For a species beside `1 waiting for you · 1 finished · 1 working` and the button, 6 rows need 75 columns and 4 rows need 70. The name and the level do give way to the pet.
- Small pictures are enlarged before the app gets them, by the largest whole factor that keeps the longer side within 240 pixels. Each pixel becomes a square with sharp edges. A species of 20 by 16 becomes 240 by 192. A pet of your own with a side of more than 120 pixels goes out as it is.
- It changes at most four times a second, because the app replaces the whole picture each time. A new pose appears within a quarter of a second. The text beside it changes at once.
- Where the app cannot draw a picture, the place stays empty and the text says everything. By the types of the mod API, that is so in a cloud session and for a remote viewer.
- If the pet named in the option cannot be read, there is no picture. The reason is shown only in the terminal. `buddy status` gives it for a pet that is not named.

**Seen in the app** on 2026-12-25, with a species in the band: the picture, the line, the level and the button stand in one row. The picture was blurry, because the app got 20 by 16 pixels and smoothed them when it enlarged them. It was also small, at 4 rows. Since then, the mod enlarges small pictures itself and the band has 6 rows. The types of the mod API (Claude Code 2.1.357) have no property that asks for sharp scaling. An image may have 2048 pixels a side, and all images of one drawing 2 MiB together.

Looked at in the desktop app on 2026-12-25 with an own pet of 178×194 pixels: the band shows it sharp at six rows, about 90 points high, with the line and the button beside it in one row. Not looked at yet: a species after the enlarging, the pane, and whether the picture changes without flicker. The tests check only what the mod hands over.

### The level

The band shows the [level](progression.md) and a bar of the way to the next one, as `Lv 6 ▰▱▱▱▱▱▱▱`. The pane adds the XP, as `1610 XP, 490 more for level 7`.

- In the band, it stands to the right of the button, or below the one line there is without bottles. The band never gets higher for it, and no bottle loses its line. If the row is too short, the bar goes first, then the level. The one-line form shows it before the button if there is room, a collapsed band does not.
- In the pane, it takes the rows below the bottles and the button. If they need all of them, it is left out.
- On the desktop app, VS Code and mobile apps, the pane has a progress bar in place of the characters. This has not been tried there.
- When the level rises, `Level 7!` stands in its place for ten seconds, in the color for success. Bottles and the waving pet stay as they are. See [the moment](progression.md#where-it-shows).
- `/pet-band` hides it with the band. `/pet-picture` leaves it in the line of text.

### Open a bottle

`/pet-open` and the button `[ Open ]` do what Enter does in `buddy watch`. They open the most urgent bottle, which then disappears everywhere, and go to its session's [pane](#jump-to-the-pane). The answer says which bottle it was and where it went, or why it did not jump. The command answers in the transcript, the button with a toast.

- The button is there while a bottle is unopened or a session still waits. It takes one line from the bottles.
- In a fullscreen terminal, click it. Everywhere in the terminal, `ctrl+x tab` moves the keys to the band or the pane, then Enter or `o` presses it. Outside fullscreen, Claude Code does not read the mouse.
- The desktop app, VS Code and mobile apps get the button too. It has been seen in the desktop app, but pressing it has not been tried on any of them. The jump happens on the machine that runs the session.
- The session you are in does not show its own finished bottle, because you have just read that reply. Opening from that session leaves it out as well. Other sessions and `buddy watch` still have it. If the session itself waits for you, it says so like any other.
- With every bottle opened, it goes to a session that still waits. Used again within a minute, it moves on to the next one.
- A single bottle cannot be chosen yet.

### Your own pet

A pet lives in `pets/<id>/` in the [data directory](architecture.md#data-directory), as `pet.json` and a sprite sheet. The ID is the name of the folder, up to 64 letters, digits, `-` and `_`. [Decision 006](decisions/006-your-own-pet.md) explains the design.

**Which pet is drawn** `buddy watch`, the strip and `buddy frames` decide alike. The first that applies counts:

1. The pet that `--pet ID` names. In the mod, that is the option "Your own pet".
2. The species that `--species` names. In the mod, that is the option "Species".
3. Your own pet, if exactly one in `pets/` can be read.
4. The species of the hatched Buddy, else `sprout`.

If the pet named with `--pet` cannot be read, `--species` or point 4 decides. With several pets and no choice, a species is drawn. So the strip, which has no options, shows your own pet only if it is the only one.

`buddy status` tells which pet is drawn if nothing is chosen, and why it is not your own. `buddy watch` writes that reason to stderr after you leave the view, or at once if its output is no terminal. The strip says nothing. `buddy frames` sends a notice only about a pet that was named. The pets are read when a view starts, so a new one appears in views and strips that open later.

Of `pet.json`, Buddy uses only `spritesheetPath`, a path inside the folder. The sheet is a PNG or a lossless WebP, 1536 pixels wide, with a transparent background and 9 to 17 rows of 208 pixels. Each row holds up to 8 frames of 192 pixels and ends at its first empty one.

| Sessions | Row, counted from 0 | Pace |
| --- | --- | --- |
| One needs you | 6, waiting | 4 frames a second |
| None does or works, and nothing has happened for 10 minutes | 0, idle, with "z"s | Holds the first frame. The second "z" comes and goes. |
| None of these, and a finished bottle is unopened | 8, review | 2 frames a second |
| None of these, and one works | 7, running | 4 frames a second |
| None of these | 0, idle | Once at 4 frames a second, then 4 seconds of rest on the first frame |

- What needs the user comes first, so a finished session hides that others work. The one-line form of the band still counts them. Beside the pet, the bottles take the lines, and the count of working sessions returns once they are opened.
- A row without frames is replaced by the idle row. The other rows are not used. Buddy records no failures, so nothing selects the failed row.
- Buddy knows no row for a [nap](domain-model.md#napping), so the pet holds still, with open eyes if it was drawn that way. Buddy adds a small "z" at its head and a larger one farther up and out, and changes nothing else about it. In `buddy watch` they are pixels of the beach. For the mod they are part of two more pictures, each sent once and only if it naps.
- The head is the filled area in the upper third of the pet that is nearest to its middle. Thin parts such as feelers do not count, and a "z" may cover a bit of them. Where the picture or the pane ends close above the head, there is only the small "z", beside the head. If the pet fills its picture, that one covers a corner of it.
- In `buddy watch`, the pet stands where a species does, drawn with the same half blocks. It gets up to 24 columns and 26 pixel rows, two to a row of text, and twice or more that where a species is also drawn larger. In a quiet pane it gets the full height, 16 pixel rows in a strip of 8 rows. It keeps its shape and the beach shows through its transparent parts. It is made smaller by averaging the pixels, so small details fade. It is made larger only by whole factors.
- If the pet named in the option of the mod cannot be read, the species appears, and a line beside it says why. Where the whole line does not fit, only the reason is shown. The one-line form of the band leaves it out. The pet is read when the stream starts. To try again, change an option or start a new session.
- Where Claude Code can draw images, the pet is a picture, elsewhere a mosaic of block characters of the same size. The types name kitty, Ghostty and, in fullscreen, iTerm2 3.5. In Rex, Claude Code 2.1.357 draws no images. In cmux the owner saw an own pet as a picture on 2026-12-25, far finer than the mosaic of the same size. tmux needs `allow-passthrough` and `focus-events`.

### The stream

The mod runs `buddy frames`, with `--species SPECIES` if one is set in `/config`, `--pet=ID` for a pet of your own and `--from=ID` for the ID of its session, and reads its stdout. Each line is one JSON object with `v`, currently 1, and a `type`. A frame, `show`, `level` or state is sent only if it differs from the last one. The first line is a frame, a picture if a pet of your own is drawn, or a notice if the one that `--pet` names cannot be.

| Type | Field | Meaning |
| --- | --- | --- |
| `frame` | `width`, `height` | Size in pixels, currently 20 by 16 |
| | `pixels` | Base64 of four bytes per pixel, red, green, blue and alpha, row by row from the top. Alpha is 255, or 0 where nothing is drawn. |
| `picture` | `id` | Number of a picture to keep. Each is sent once, right before it is first shown. Only for a [pet of your own](#your-own-pet). |
| | `width`, `height` | At most 192 by 208. All pictures of a stream have the same size. |
| | `pixels` | As in a frame, with any alpha |
| `show` | `picture` | Shows the picture with this ID. Stands in for a frame. |
| `notice` | `text` | One line for the user, such as why a pet cannot be shown. Frames of the species follow. |
| `buddy` | `name` | What the [hatched Buddy](domain-model.md#the-buddy) is called now, or `null` if it is gone from the logs. Sent again when it is renamed. Not sent before one has hatched. |
| `state` | `waiting` | Sessions that wait for the user, also after their bottles were opened. The pet waves while there is one. No field tells of a [nap](domain-model.md#napping), only the pictures show it. |
| | `working` | Sessions that work |
| | `bottles` | Unopened bottles, at most 200, in the [order](domain-model.md#state) in which they open: the longest wait first, then the latest finished. With `--from`, without the finished bottle of that Claude Code session on this device, which then does not change the pose either. |
| `level` | `level`, `xp` | The [level](progression.md) and the total XP |
| | `level_xp`, `next_level_xp` | The totals at which this level started and the next one starts |
| | `rose` | `true` if this message brings a higher level than every one before it in this stream, also if it skips some. The first message is never a rise. A message about more XP in the same level says `false`, which does not end the moment. The reader decides how long that lasts. |

The first `level`, and before it `buddy` if there is one, come before the first `state`. Its number fields have the names that `buddy level --json` uses.

Each bottle has `urgent`, `at` in milliseconds since the Unix epoch, and `lines`, its text from complete to shortest. A reader skips types it does not know and refuses another `v`. So a mod from before `buddy` ignores that line and says `Buddy`. It always asks for a species, by default `sprout`, and so never shows the hatched one.

Without `--species` and a [pet of your own](#your-own-pet), the frames show the species of the hatched Buddy. A mod from before `hatched` always asks for a species, so it shows your own pet only if its option names one. Later ones can draw a pet they did not ask for. A hatch that arrives while the stream runs, as with a [sync](sync.md#syncing-by-itself), changes the name and the frames at the next look at the logs, within about 0.4 seconds. A rename changes the name in the same way, and with it the band and the title of an open pane. The mod checks the name again: it removes control characters and those that turn the direction of text, and keeps at most 32 characters.

### What the mod reads

The mod reads the stream, the answers of [`buddy open`](#open-from-a-program), the ID of its session, its three options, its own stored choices about the band and its picture, and `HOME`. It does not read prompts, messages, tool calls, files (also not those of a pet) or the event logs, and it uses no network. If [sync](sync.md#syncing-by-itself) is set up, `buddy frames` and `buddy open` start syncs, which do.

The model never sees the pet or the text of a bottle. After a command, its next request holds the name of the command, and for `/pet`, `/pet-band` and `/pet-picture` also the answer.

### Lifecycle

- Each Claude Code session that has a surface to draw on runs one child. `claude -p` runs none.
- Without the binary on the `PATH`, the mod tries `~/.cargo/bin/buddy`.
- If the child ends, cannot start, does not send a stream of version 1, or has not sent a picture and the state ten seconds after it started, a line of text says so. If there is no binary, the band says it for one minute and then shows nothing until Claude Code is started again, also after `/clear` or `/resume`, while `/pet` goes on saying why. The mod tries again after one second, then after twice as long each time, up to a minute.
- The child [ends with its session](architecture.md#the-stream), also when Claude Code is killed.
- When `/clear`, `/resume` or a branch puts another session in place of this one, the mod starts the child again with the new ID. The previous session is then one like any other, so its finished bottle appears.
- With the picture hidden by `/pet-picture`, the child runs on, because the pane and the desktop app may need its pictures at any time. The band then gets no mosaic, no image and no repaint, and is redrawn only for news.
- When repaints are refused because the drawing is off screen, the mod soon tries only one in eight. The same goes for finding out whether the terminal shows images.
- A binary from before `--pet` exits when a pet is set, which ends in the line about being up to date. Without a pet in the option, old and new versions of both work together. A binary from before it looked for a single pet shows the species then. A binary from before `--from` is started again without it and lists the session's own finished bottle. With a binary from before `level`, no level is shown, and a mod from before it skips the message. A binary from before `buddy open` still shows the pet, and opening asks whether it is up to date.
- `buddy open` runs only when asked, once at a time, with the program that sends the stream. The mod stops it after ten seconds.

## Planned

| Surface | Planned contract |
| --- | --- |
| CLI | Human output by default. JSON for scripts. Diagnostics go to stderr. |
| MCP server | Typed access to status and learned skills over stdio. Reserve stdout for protocol messages. |

### Commands of the mod

Detect conflicting shortcuts and leave them intact.

The mod's commands are `/pet`, `/pet-open`, `/pet-band` and `/pet-picture`. It does not register `/buddy`. Document the verified invocation and tested host version for each adapter. Always provide a shell fallback. Test a missing host and connection loss. A broken adapter must leave standalone use available.

### MCP and workspace grants

Start with no MCP access. During connection, the local user may approve individual worktree roots after seeing their canonical paths. Store each exact root and its permitted operations per connection in device-local settings outside repositories and outside `events/`. Only the local user can change grants. Neither agent requests nor repository files can grant access. Disconnect revokes the connection's grants.

Require an absolute workspace root on each MCP call. Resolve it again and compare it with the current grant before inspecting the workspace. Reject missing, revoked, unresolvable or mismatched roots, including symlink escapes, neighboring directories and nested repositories. Bind inspection to the validated directory and fail closed if it changes or metadata points outside the grant. The first version may reject linked worktrees. Return `workspace_denied` without invoking the skill or awarding XP.

Hooks cannot grant permissions or certify a successful skill execution.

### Measuring delegation

Compare direct agent execution with a Buddy call on identical fixture repositories using the same host, model, task and initial context. Include discovery, tool results and retries. Record answer correctness, input and output tokens, latency and any secondary inference separately. Report unavailable metrics as unknown. A shorter tool response alone does not establish total savings.
