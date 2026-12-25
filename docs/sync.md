# Sync

**One transport exists: a git repository. Set it up once, then Buddy syncs by itself.** Tests cover two devices and one repository on the same disk. It has been tried with a private repository on GitHub and two Macs: an event of one arrived on the other within a minute, without a command on either.

## Use a git repository

Create an empty private repository, for example on GitHub. Then run this on every device:

```sh
buddy sync git git@github.com:you/buddy-events.git
```

This remembers the repository and syncs. From then on, Buddy [syncs by itself](#syncing-by-itself). These commands exist for the rest:

| Command | What it does |
| --- | --- |
| `buddy sync status` | Says [how sync is doing](#what-buddy-sync-status-shows) |
| `buddy sync` | Syncs at once. Receives the logs of the other devices, sends this device's log and says so in one line |
| `buddy sync git <URL>` | Uses another repository, and forgets what was fetched from the old one. With the same address, it builds the local repository again. |
| `buddy sync off` | Forgets the repository. Logs that arrived stay on the device, and the repository stays as it is. |

Buddy runs your own `git`, version 2.31 or later, with your credential helper and ssh setup. Git itself does not ask for a password, neither in the terminal nor in a window of an askpass program. A sync without access fails, so set it up first. Two others may still ask. A credential helper can open a window of its own. `ssh` opens none (from OpenSSH 8.4 on), but it can ask in the terminal for the passphrase of a key or whether to trust a host, until the [time limit](#the-git-transport). An ssh agent and a known host avoid that. The address may be `https://`, `ssh://`, `user@host:path`, `file://` or a local path.

Sync signs in as the device, the same from every session. A login in the environment of one terminal or agent session is therefore not passed on to git: `GH_TOKEN`, `GITHUB_TOKEN`, `GH_ENTERPRISE_TOKEN` and `GITHUB_ENTERPRISE_TOKEN`. The credential helper of `gh` prefers these, and a sync started from such a session would sign in as an account that may not see the repository, which GitHub reports as "not found". If such a variable is your only login, use an ssh address, or store a login with `gh auth login` or another credential helper.

A failure of these commands is one line on stderr and exit code 1. A log that is refused is named on stderr by `buddy sync`, and the rest still syncs.

## Syncing by itself

There is no service, and nothing is installed. Hooks send, views receive. [Decision 008](decisions/008-who-runs-sync.md) gives the reasons.

- **Sending** When a hook records an event, a bottle is opened with `buddy open` or in `buddy watch`, or a Buddy hatches or is renamed, Buddy starts a sync in the background. The hook does not wait for it, and it cannot fail because of it.
- **Receiving** While `buddy watch` or `buddy frames` runs, it starts a sync when the last one is 30 seconds old. All views on a device share one record of the last sync, so ten Claude Code sessions sync as often as one. Without a view, nothing is fetched until this device sends something. Every sync does both.

| Pause | Length |
| --- | --- |
| Before the first sync for a new event | None, or the rest of the next one |
| Between a sync and the next one for a new event | 3 seconds |
| Between syncs while a view runs | 30 seconds |
| After failures | 30 seconds, then twice as long each time, up to 10 minutes |

A background sync is another run of the same binary with a hidden command. It holds none of the pipes of the hook, prints nothing and has no terminal. So neither git nor ssh can ask anything in the middle of your work. What needs an answer fails instead, and the status tells why. A credential helper can still open a window of its own.

**One at a time** A request is an empty file, `sync.wanted`. A sync removes it before it reads the log, so an event recorded later asks again. Any number of requests during a sync make exactly one more follow. One background process holds `sync-background.lock` and does them all. Others that start meanwhile end at once.

**Without a network** An event is recorded as always and stays requested. The background process waits for the pauses after a failure and tries again, for about 15 minutes in total. Once the pause is 10 minutes long, it ends. After that, the next event or an open view tries again, but only when the pause is over. A sync by hand never waits for a pause, and the pauses start over if it fails. An event that it could not send is tried again in the background. If you interrupt it, the last result still counts.

**If the background process is killed** A process that is ended at once, or a machine that restarts, forgets the request it was working on. Nothing runs then that could remember it, so nothing is kept for that case. The next event or the next open view on this device sends the whole log, and the event with it.

### What `buddy sync status` shows

```text
Sync is set up with github.com:you/buddy-events.git.
It last worked 12m ago.
The latest attempt failed 1m ago: git fetch failed: Could not resolve host: github.com
```

The last line appears only if the latest attempt failed. The address is shown without its login. The exit code is 0 if sync is set up and the latest attempt worked or none was made yet, and 1 otherwise. Logs that were refused are not mentioned here, only by `buddy sync`.

## What syncs

Only copies of the logs in `events/` in the [data directory](architecture.md#data-directory). Each device writes one file there, named after its device ID. Never sync the whole data directory. It holds the device ID, and two devices with the same ID would write to the same file. It also holds the device name, which reaches other devices only [inside events](#labels), the address of the repository, the record of the last syncs, and the terminal panes of this device's sessions, which mean nothing elsewhere.

## Why copying files is safe

- Each file has a single writer, so there are no conflicting edits.
- State is the union of all files, in any order.
- Duplicate event IDs count once, so repeated or overlapping copies are harmless.
- An incomplete final line waits until the rest arrives. Buddy reads a file again when it is replaced or shrinks.

The [merge rules](decisions/004-event-logs.md#merge-rules) are the contract every transport relies on.

## Labels

Buddy never records the host name. Each device has a name instead, which its events carry as `device_label`. By default it is `device-` and the first four characters of the device ID. `buddy device-name <NAME>` sets another one, and `buddy device-name` prints it.

Logs from before this rule still hold the host name. Buddy does not rewrite them on the device. **Every transport must therefore follow one rule: what leaves the device carries the current device name in every line, also in lines written earlier.** So a transport sends a copy of this device's log with the label replaced, never the log itself. `exchange` in `sync` makes this copy for every transport.

On the device itself, `buddy watch`, `buddy open` and `buddy frames` follow the same rule when they show a bottle. An event of this device appears under its current name, whatever its line says. An event of another device appears under the name it carries. The name is read again each time, so a new one shows with the next bottle you open and, inside Claude Code, within a second.

The name of each session's working directory still travels with the log. Every device that receives the log can see it, and so can the provider of the transport. That is accepted for a private repository of the user's own.

## The contract of a transport

A transport does three things. It **lists** the devices whose logs the other side holds, **reads one** of these logs, and **sends** a copy of this device's log. Everything else is the same for all of them and happens in `exchange`, in this order:

1. List the devices. One counts only if its ID is a UUID in lowercase and not this device's own. This device's log is never taken from a transport. With more than 64 other devices, stop before any log is read.
2. Read the logs one at a time, so that only one is in memory. Refuse one above 32 MiB.
3. Keep only complete lines that are JSON objects written by that device. A log without any such line is refused.
4. Replace `events/<device-id>.jsonl` as a whole, and only if it differs. A log the transport no longer has stays on the device.
5. Send a copy of this device's log. It holds only its own complete lines, each under the [current name](#labels). All other fields keep their values exactly as written, also those this version does not know. Only their order may change, and of a field that appears twice the last one counts. The same log and name always give the same bytes. A copy above 32 MiB is not sent, and the command fails.

Nothing received becomes a command or a file path, except for a device ID that passed step 1. `sync.lock` is held for the whole run. A second run waits up to five seconds for it, then a command gives up and a background process goes on waiting.

## The git transport

Each device has one branch, `device/<device-id>`. It holds one file, `events.jsonl`, in a single commit without a parent. Every send replaces that commit with a forced push. [Decision 007](decisions/007-sync-transports.md) gives the reasons.

- The commit has a fixed author, `Buddy <buddy@localhost>`, and a fixed date. The same log gives the same commit, and then nothing is pushed.
- Buddy works in a bare repository of its own, `sync/git` in the data directory. It has no work tree and runs no hooks.
- Commands on the local repository may take 30 seconds each, fetch and push 120 seconds each. After that, Buddy ends git: first it asks, so that git removes its lock files, and two seconds later it insists. A signal to Buddy (SIGINT, SIGTERM or SIGHUP) does the same at once.
- Without a terminal, as in a background job, whatever git started ends with it, such as `ssh` or a credential helper. Only a program that moved into a process group of its own is not reached. This also happens when git fails. Buddy waits until they are gone, for at most five seconds, before another sync may start. After a command that succeeded, what it left running stays, such as a shared ssh connection or a cache for logins.
- With a terminal, git shares it with Buddy, so that `ssh` can ask there and Ctrl-C reaches all of them. A program that git started may then outlive the time limit, or a signal sent to Buddy alone. What counts is whether Buddy has a terminal at all, not whether its input comes from one, because `ssh` opens the terminal itself.
- An address is refused if it starts with `-`, holds control characters or names a remote helper, as `ext::` does. It is kept in `sync.json`, which only the user may read, because it can hold a token.
- Settings of yours for a git remote never apply, because Buddy gives its remote a new random name in every run. Neither do your push options or signing. Your credential helper and ssh setup still do. So do your address rewrites, `url.*.insteadOf` and `url.*.pushInsteadOf`, as for every other git command: if one of them sends pushes for this address elsewhere, the logs go there too. Both must lead to the same repository: Buddy pushes only when the log differs from what it fetched.
- Logins are removed from what git says before any of it is shown.
- The size of a log is checked before it is read. Other branches are ignored.
- The repository must allow forced pushes to `device/*`.

## Planned transports

1. A folder that OneDrive, Dropbox, iCloud Drive or Syncthing already syncs, holding copies of the logs.
2. [iroh](https://www.iroh.computer/), directly between devices.
3. Copying over ssh or a hosted relay, only if the others prove too slow or too hard to set up.

## Open questions

- **Cost** Buddy [syncs by itself](#syncing-by-itself), every 30 seconds while a view runs. What does that cost in battery and in requests to the provider?
- **Latency** How long does "needs you" take to reach another device? The sender starts at once, or three seconds after its last sync. A view on the receiving side looks every 30 seconds, and both syncs take their time. After failures it takes longer. This is still unmeasured between real devices. Is 30 seconds short enough?
- **Clock skew** Freshness compares the writer's time with the local clock. A device that runs ahead keeps its bottles too long, and one that runs behind loses them early. Sessions that work or wait on the device that runs ahead also count for too long, and while they count, the Buddy does not [nap](domain-model.md#napping). How much skew is common?
- **Growth and compaction** Logs only grow, `buddy watch` reads them completely at start, and every changed log is sent as a whole. At 32 MiB, a device can no longer send. A device may only rewrite its own file, and other devices must accept the shorter one. IDs of opened bottles must survive as long as the bottles. The counts behind the [level](progression.md#what-follows-from-this) must be carried forward.
- **Growth of the local repository** Every replaced commit leaves its objects in `sync/git` until git cleans up by itself. Running `buddy sync git <URL>` again starts it afresh. Is that enough now that every event can cause a sync? The remote keeps replaced commits for as long as its provider decides, so old events do not vanish at once.
- **A remote that goes back** Buddy takes what the branch holds. A remote that returns to an older state, by accident or on purpose, makes the received log shorter and can bring back opened bottles until that device syncs again. Should a reader notice?
- **Identity** Answered. A second device adopts the Buddy by syncing, because the earliest hatch in all logs [is the Buddy](decisions/011-identity-from-the-event-logs.md). If both hatched one before their first sync, they agree on the earlier one after it.
- **Copied devices** A machine restored from a backup of another starts with the same device ID. Both then replace each other's branch, and neither takes in the other's events. How does Buddy notice?
- **Forged device IDs** Answered in part. A log that arrives through a transport cannot hold events of another device, and cannot replace this device's own log. But whoever may write to the repository can still write the branch of any other device, because events are not signed. They can also open any bottle, replace the Buddy with an earlier hatch, rename it, or reuse an event ID so that one of the two events is ignored. Files put into `events/` by other means are not checked. An event with this device's ID there can only select a [pane this device recorded](agent-integration.md#jump-to-the-pane), and only when the user opens a bottle.
- **Unreadable logs** Answered for logs that arrive through a transport. They are complete before they get their name in `events/`, so a reader never sees one that is still arriving. For a file that something else puts there, a reader skips what it cannot read and tries again at its next look. `buddy open` looks once and may miss it.
- **A hostile remote** Limits apply to logs, after git has fetched them. Nothing but the deadline limits how much a remote can make git download.
- **Working directories** The [names of working directories](#labels) are visible to the provider of the transport. Is that also acceptable for transports other than a private repository of the user's own?
