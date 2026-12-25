# 012 — Local time from the time zone files

**Status** Proposed

The beach in `buddy watch` has a [time of day](../architecture.md#time-of-day). The standard library knows only UTC, so Buddy needs the time zone of the device.

## The dependency

| Crate | Why |
| --- | --- |
| `jiff` | Finds the zone of the device and applies its rules, with summer time |

- It reads `TZ`, else `/etc/localtime`, and the zone files of the system, in Rust. It never calls `localtime` of the C library, which reads the environment without a lock. `buddy watch` has several threads, so that would not be safe there.
- It looks at the zone again every five minutes. A view that stays open follows a journey and the change to summer time.
- Only three of its features are on: the standard library, the zone of the system and the zone files. Its own copy of the zone database stays out. On macOS and Linux this builds two more crates, `jiff` and `jiff-core`.

Only `src/store.rs` uses it, beside the clock. The drawing gets whole minutes since midnight. The [journal](../domain-model.md#the-journal) gets the moments at which the last days started, so days of 23 or 25 hours are right.

## Alternatives

**`time`** is already built, because `ratatui` uses it. On Unix it refuses to tell the local offset once a process has more than one thread. Asking before the first thread starts would keep the offset of that moment, also after the change to summer time.

**`chrono`** reads the zone files itself too. It builds more crates on macOS, and Buddy needs nothing it does better.

**Reading `/etc/localtime` here** would need no crate. It means parsing the zone files and the rules for the years after their tables. That is much code for the color of a sky.

**The real sunrise** would need to know where the device is. Buddy does not ask for that, so the hours are fixed.

## Consequences

- In summer or far from the equator, the beach can be dark while the sun shines, or the other way round.
- Without a zone the beach shows noon, as it did before. The days of the journal are then those of UTC. Nothing says so, because no news depends on it.
