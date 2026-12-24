# 007 — Transports exchange copies, git keeps one commit per device

**Status** Proposed

The first [transport](../sync.md) is a private git repository. A synced folder, iroh and others should be able to follow without new rules.

## Copies, not the directory

A transport lists the devices the other side holds, reads the log of one of them, and sends a copy of this device's log. It decides nothing about their content. One function, `exchange`, builds the outgoing copy, checks what arrives and writes it to `events/`. It takes one log at a time, so that memory does not grow with the number of devices. A new transport cannot forget the [label rule](../sync.md#labels) or a check.

**Syncing `events/` itself** would need no code for a folder that is already synced. It was not chosen, because:

- Older lines hold the host name, and they would leave the device.
- The directory would take whatever the other side puts there, including a new version of this device's own log.
- Sync tools leave conflicted copies and files that are only partly there.

## Git: one replaced commit per device

Each device has the branch `device/<device-id>` with one file in one commit without a parent. Every send replaces it.

- Only one device writes a branch, so a push never conflicts. No merge, rebase or retry is needed.
- The history does not grow, on no device and not in the branches of the remote.
- Author and date are fixed. The commit names neither the user nor the machine, and an unchanged log gives the same commit.

**The remote has a new random name in every run.** Git adds the settings of the user to those of Buddy. With a fixed name, a global `remote.origin.pushurl` would send the logs to another repository. Emptying the inherited keys was not chosen, because that does not work for all of them, such as `vcs`. The address does not take the place of the name, because it can hold a token and would then be an argument.

**One shared branch with a rebase** is what a person would do. It was not chosen, because:

- Two devices that push at the same time make one of them fetch, rebase and try again.
- Its history grows with every sync, although the logs already are the history.
- An interrupted rebase leaves a state that Buddy would have to repair.
- Every device could change every file.

**A git library** was not chosen. The `git` program already knows how the user signs in to GitHub, and it adds no dependency.

## Consequences

- `git` must be installed.
- Every change sends the whole log. Git compresses it, but the cost grows until logs are compacted.
- The repository shows a branch for each device, and no useful history. It should hold nothing else.
- A device that went away keeps its branch until the user deletes it. Its log stays on the devices that received it.
- Trust ends at the repository. Whoever can write to it can write any device's branch.
