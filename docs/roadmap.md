# Roadmap

The first milestone proves that a companion can do useful work and remember it. Each row describes an independently reviewable change. Sequence numbers indicate dependencies, not reserved PR numbers.

## v0.1

| Step | Deliverable | Acceptance criteria |
| --- | --- | --- |
| 1 | Rust CLI and local storage | Hatch a named Buddy in an empty data directory. Status in another process reports the same identity. A second hatch preserves existing data. |
| 2 | Progression and journal | A fixture completion updates XP and mastery once across concurrent retries. An interrupted transaction leaves neither a partial award nor a partial journal entry. |
| 3 | First useful skill | Learn and run `git-summary` inside a fixture repository. Check the compact result and persisted mastery. Outside a repository, return a clear error with no award. |
| 4 | Terminal companion | Choose among three original species. Watch idle, working and completion states in a separate pane. Resizing and quitting restore a usable terminal. Provide a static fallback. |
| 5 | Agent adapters | Connect Claude Code and Codex separately with explicit consent. Verify session attribution, concurrent sessions and clean removal. Document supported versions and any host-specific limits. |
| 6 | MCP access | Invoke the same Git summary through stdio MCP and CLI. Verify result parity, a single award per execution and no terminal output on the protocol stream. |
| 7 | Release | Test a clean install and upgrade on each declared platform. Publish installation, recovery and integration instructions alongside tested binaries. |

Steps 1–3 form the first end-to-end demo. Work on the renderer and host adapters can proceed independently once the event contract stabilizes.

## After v0.1

- Add structured test-failure extraction. Benchmark direct agent use against delegated execution before claiming savings.
- Introduce external tools and downstream MCP workflows with enforceable permissions. Add a scheduler only when a skill needs to outlive its caller.
- Explore branching evolution, optional model-backed skills and selective cross-device sync separately. Each needs a design review before implementation.

## Decisions still open

Choose the initial species and XP curve through playtesting. Define supported OS and host versions from integration tests. Decide synchronization conflict rules before allowing multiple devices to change a single Buddy offline.
