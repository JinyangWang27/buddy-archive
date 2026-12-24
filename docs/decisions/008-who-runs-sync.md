# 008 — Hooks send, views receive

**Status** Proposed

[Sync](../sync.md#syncing-by-itself) should run without a command. Something has to start it.

## The processes that are there anyway

An event has to leave when it is recorded, and that is when a hook runs. News from elsewhere matters when someone looks, and that is when a view runs. So both start a short background run of the same binary.

- There is no daemon and nothing to install. Without sync, nothing is started at all.
- A hook only starts it. It must never wait, because the agent waits for the hook.
- The background run has no terminal, so nothing can ask for a password in the middle of an agent session. It gets there by starting a session of its own as its first step. That needs no `unsafe` code, unlike doing it before the program starts.
- One process at a time does the work, found by a lock that ends with it. Requests are a file and not a queue, because one sync sends everything.
- The last sync is recorded in the data directory. Views decide by this record, so that several of them do not sync more often than one.
- Failures are silent where they happen. The record keeps the reason for `buddy sync status`.

**A background run stays for a while after a failure.** An agent that waits for the user records nothing more. If its last event met a network that was gone for a moment, no hook would come to send it again. So the process tries again by itself, for about 15 minutes. It does not stay longer, or a laptop without a network would have a daemon after all.

## Alternatives

**A service of launchd or systemd** would also receive without a view and retry for as long as it takes. It was not chosen, because it has to be installed, updated and removed on each system, and it runs when nobody uses Buddy. Nobody looks without a view.

**Syncing only on demand**, when a view opens or the user types a command, was not chosen. The device that waits for the user is the one where nobody is looking, so its news would never leave.

**Syncing within the hook** was not chosen. A fetch and a push take seconds, and without a network much longer.

## Consequences

- "Needs you" reaches an open view within the interval of 30 seconds plus the time of two syncs, unless something fails.
- After about 15 minutes of failures, an event waits for the next event or view on its device.
- What `ssh` would ask in a terminal, such as a passphrase, fails. An agent or a key without one is needed.
- While a view is open, git runs every 30 seconds, also when nothing is new.
