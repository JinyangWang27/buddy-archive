# 005 — The pet inside Claude Code

**Status** Proposed

Buddy is a triage tool for agent sessions that happens to be a pet. It is not a pet platform. A pane of its own only helps while it is visible, so the pet should also appear in every Claude Code session, where the user already looks.

Draw it with a Claude Code mod in `claude-mod/`, fed by a stream from the binary, `buddy frames`. The mod packs pixels into cells and lays out text. The art, the animation and the rules about sessions stay in Rust.

## Why

- **One renderer.** `buddy watch` and the mod show the same Buddy from the same function of time, look and scene. A copy of the art in TypeScript would drift.
- **Any terminal.** Claude Code draws the cells itself, so this works wherever Claude Code runs, without Rex, tmux or an image protocol.
- **Hardly any tokens.** The mod draws and registers a few commands. The model never sees the pet or a bottle, only that a command was run.

## Wire format

One JSON object per line, each with a version `v` and a `type`. The [integration spec](../agent-integration.md#the-stream) lists the fields.

- **Raw pixels, not terminal cells.** One frame serves the band at single size and the pane at double size. A cell packs two pixels in a format that belongs to the mod API, so only the mod knows it. A frame takes about 1.8 KB, and about two a second are sent while nothing waits.
- **Alpha marks the background.** The pet stands on the user's own theme. It has no shadow, because the sand color of the beach looks like a mistake on both dark and light themes.
- **State as data.** The mod never parses text meant for people. A bottle carries the lines `buddy watch` already composes, its urgency and its time, and nothing else about the session.
- **Only changes are sent.** There is no keep-alive. The pet breathes, so a frame follows every few seconds, and the end of the stream tells the mod that the process is gone.

A pet of the user's own adds messages to this format, see [decision 006](006-your-own-pet.md).

## Machine output without animation

[AGENTS.md](../../AGENTS.md) asks to keep machine output free of animation and diagnostics. That rule protects output that scripts and agents read. `buddy frames` is a rendering surface, like the screen of `buddy watch`, and animation is its content. The rule still holds in three ways:

- No other command is animated. `buddy open` answers with one JSON object. `buddy hook` stays silent on stdout, and `buddy watch` in a pipe prints plain lines.
- State and frames are separate messages, so a reader of the state can skip every frame by its type.
- Diagnostics never enter the stream. Errors go to stderr.

## Limits

- The pet appears only in the terminal and the desktop app. VS Code and mobile apps get a line of text. The desktop app takes no repaints, so each new picture is a redraw, at most four a second.
- Claude Code paints at most 1,024 pairs of colors at once. One Buddy needs a few dozen.
- In fullscreen, the band and the prompt share at most half of the terminal's rows. The pet takes eight, so short terminals get one line of text.
- The mod API is new and may change with any Claude Code release.
- Each Claude Code session runs one child process. It takes about 0.1% of a core and 3 MB of memory.
- Pets in several sessions do not move in step.
