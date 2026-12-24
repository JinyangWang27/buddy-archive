# Sync

**No transport is implemented or tested yet.** The storage format is ready for one. Tests cover reading a second device's file that appears in the directory. They do not cover a real sync tool.

## What syncs

Only `events/` in the [data directory](architecture.md#data-directory). Each device writes one file there, named after its device ID. Never sync the whole data directory. It holds the device ID, and two devices with the same ID would write to the same file. It also holds the device name, which reaches other devices only [inside events](#labels), and the terminal panes of this device's sessions, which mean nothing elsewhere.

## Why any file transport is safe

- Each file has a single writer, so there are no conflicting edits.
- State is the union of all files, in any order.
- Duplicate event IDs count once, so repeated or overlapping copies are harmless.
- An incomplete final line waits until the rest arrives. Buddy reads a file again when it is replaced or shrinks.

The [merge rules](decisions/004-event-logs.md#merge-rules) are the contract every transport relies on.

## Labels

Buddy never records the host name. Each device has a name instead, which its events carry as `device_label`. By default it is `device-` and the first four characters of the device ID. `buddy device-name <NAME>` sets another one, and `buddy device-name` prints it.

Logs from before this rule still hold the host name. Buddy does not rewrite them on the device. **Every transport must therefore follow one rule: what leaves the device carries the current device name in every line, also in lines written earlier.** So a transport sends a copy of this device's log with the label replaced, never the log itself. No transport exists yet, so nothing does this today.

The name of each session's working directory still travels with the log. Every device that receives the log can see it, and so can the provider of the transport. That is accepted for a private repository of the user's own.

## Planned transports

1. A folder the user already syncs, such as Syncthing or iCloud Drive, holding copies of the logs.
2. `buddy sync <ssh host>`, which copies the logs in both directions.
3. A hosted relay, only if the first two prove too slow.

## Open questions

- **Latency** How long does "needs you" take to reach another device through a synced folder? A signal that arrives after minutes has lost most of its value.
- **Clock skew** Freshness compares the writer's time with the local clock. A device that runs ahead keeps its bottles too long, and one that runs behind loses them early. How much skew is common?
- **Growth and compaction** Logs only grow, and `buddy watch` reads them completely at start. A device may only rewrite its own file, and other devices must accept the shorter one. IDs of opened bottles must survive as long as the bottles.
- **Identity** How does a second device adopt an existing Buddy instead of hatching its own?
- **Copied devices** A machine restored from a backup of another starts with the same device ID. How does Buddy notice?
- **Forged device IDs** Device IDs are visible in synced logs, so another device could write an event that carries this device's ID. Today that can only select a [pane this device recorded](agent-integration.md#jump-to-the-pane), and only when the user opens a bottle. Should a reader reject events whose device does not match the file name? That would also drop the copies of a file that sync tools leave, which [decision 004](decisions/004-event-logs.md#merge-rules) accepts.
- **Unreadable logs** A reader skips a log it cannot read and tries again at its next look. `buddy open` looks once, so with a log that a sync tool has not fetched yet it may answer that nothing waits, or open a less urgent bottle. Should the one-shot commands fail instead, and how does a reader tell a file that is still arriving from one that is broken?
- **Working directories** The [names of working directories](#labels) are visible to the provider of the transport. Is that also acceptable for transports other than a private repository of the user's own?
