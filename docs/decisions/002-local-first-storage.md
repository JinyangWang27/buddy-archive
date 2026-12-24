# 002 — Device-local SQLite and an event journal

**Status** Proposed, storage revised by [004](004-event-logs.md)

> Per-device event logs are now the source of truth. SQLite is at most a local cache derived from them, and [XP](010-xp-from-the-event-logs.md) is worked out from the logs too.

Concurrent local processes need durable progression without a user-operated service.

Store current state and a minimal append-only journal in one local SQLite database. Commit awards and journal entries atomically. Read current state directly. Full replay is outside the MVP.

Each installation starts independently. Never require users to share a live database file. Future sync may exchange selected events using stable IDs. Before enabling it, resolve identity pairing, concurrent renames, conflicting evolutions and rule-version differences. Keep grants, credentials, workspace paths and running processes local.
