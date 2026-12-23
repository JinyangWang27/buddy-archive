# Coding agent integration

The standalone CLI is the reference interface. Agent integrations are optional. A user can work in multiple repositories through Claude Code and Codex while sharing local Buddy progression.

| Surface | Planned contract |
| --- | --- |
| CLI | Human output by default. JSON for scripts. Diagnostics go to stderr. |
| Terminal pane | `buddy watch` renders activity independently of the host UI. |
| Host adapter | Normalize lifecycle events and expose a host-specific shortcut where supported. |
| MCP server | Provide typed access to status and the learned Git summary operation over stdio. Reserve stdout for protocol messages. |

## Connect and disconnect

`buddy connect claude` and `buddy connect codex` should preview configuration changes, ask before writing and preserve existing settings. Reconnecting must be idempotent. Disconnect removes only Buddy-managed entries. Detect conflicting shortcuts and leave them intact.

Treat `/buddy` as a desired shortcut where available. Document the verified invocation and tested host version for each adapter. Always provide a shell fallback.

## Workspace grants

Start with no MCP access. During connection, the local user may approve individual worktree roots after seeing their canonical paths. Store each exact root and its permitted operations per connection in device-local settings outside repositories. Only the local user can change grants. Neither agent requests nor repository files can grant access. Disconnect revokes the connection's grants.

Require an absolute workspace root on each MCP call. Resolve it again and compare it with the current grant before inspecting Git metadata. Reject missing, revoked, unresolvable or mismatched roots, including symlink escapes, neighboring directories and nested repositories. Bind inspection to the validated directory and fail closed if it changes or metadata points outside the grant. v0.1 may reject linked worktrees. Return `workspace_denied` without invoking the skill or awarding XP.

## Data flow

Accept minimal lifecycle metadata, including host, session ID and activity type. Validate workspace scope on each execution. Do not ingest prompts, source files or complete transcripts for progression. Hooks cannot grant permissions or certify a successful skill execution.

Test overlapping sessions in different repositories, duplicate notifications, malformed events, a missing host and connection loss. A broken adapter must leave standalone use available.

## Measuring delegation

Compare direct agent execution with a Buddy call on identical fixture repositories using the same host, model, task and initial context. Include discovery, tool results and retries. Record answer correctness, input and output tokens, latency and any secondary inference separately. Report unavailable metrics as unknown. A shorter tool response alone does not establish total savings.
