# Architecture

Start with one Rust package. The binary wires dependencies together. Library modules hold behavior shared across processes.

```mermaid
flowchart TD
    CLI[CLI and terminal view] --> App[Application handlers]
    Host[Agent hooks and MCP server] --> App
    App --> Domain[Domain rules]
    App --> Ports[Storage and execution interfaces]
    SQLite[SQLite adapter] -. implements .-> Ports
    Git[Git adapter] -. implements .-> Ports
```

Arrows represent source dependencies. The application calls concrete adapters through the interfaces it owns. Introduce a trait where substitution or testing needs one.

| Module | Responsibility |
| --- | --- |
| presentation | Parse commands with clap, draw the optional Ratatui view, translate host and MCP requests. |
| application | Resolve the local Buddy, validate requests, authorize execution and coordinate transactions. |
| domain | Define identity, progression and mastery rules using supplied inputs. |
| infrastructure | Implement persistence, Git inspection and host configuration. Keep external protocols out of the domain. |

## Execution path

1. The handler resolves the workspace and learned skill, checks policy and assigns a fresh execution ID per CLI or MCP invocation.
2. Commit an activity row keyed by execution ID before starting work. If this fails, stop before execution. The executor inspects the repository outside the database write transaction. It returns a bounded result or typed failure.
3. On success, open a short SQLite transaction. Insert a uniquely keyed completion and apply its progression only if newly inserted. Read current state inside the transaction to avoid overwriting concurrent awards.
4. Commit before reporting earned XP. Retry only transient accounting failures within this process, using the same execution ID and a bounded retry budget. A matching committed completion confirms success after a lost acknowledgement. Never repeat the skill during retries. On a permanent error or exhausted budget, return `progression_unconfirmed` (nonzero CLI exit or MCP tool error) explaining that the skill produced a result but the award could not be confirmed. After exit there is no accounting retry. A new invocation starts new work.

The journal prevents duplicate awards. It cannot guarantee exactly-once execution of an external side effect. The initial skill is read-only. Future mutating tools need their own retry and reconciliation policies.

## Processes and storage

Each CLI invocation opens the device-local database. `buddy watch` polls SQLite every 250 ms for progression and live activity rows. Each worker sets a 30-second expiry using the device clock and renews it every 10 seconds while running. Show working while any lease for this Buddy is live. Fast runs may go straight to completion, driven by the journal. Delete the row in the success transaction or attempt cleanup on failure and cancellation. Ignore expired rows after crashes or failed cleanup and prune them on later writes. Activity never grants XP. Closing it leaves the Buddy intact. An MCP process lives for its client connection. No always-on service is required for v0.1.

Use versioned migrations, a bounded wait for writer contention and actionable errors. Keep data outside individual repositories. Test upgrades against prior database fixtures.

## Proposed decisions

- [001 — Rust and terminal interfaces](decisions/001-rust.md)
- [002 — Local-first storage](decisions/002-local-first-storage.md)
- [003 — Deterministic execution](decisions/003-deterministic-runtime.md)
