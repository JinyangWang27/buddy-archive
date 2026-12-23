# Buddy

Buddy is a proposed terminal companion that grows as it helps you work with coding agents. One pet follows you across local projects and sessions. You can teach it a task, run it from the shell, and let an agent request the same result.

**Design stage.** This repository contains specifications and an early prototype of the companion view. Run `cargo run -- watch` in a truecolor terminal to see it, and press `q` to leave. Add `--species ember` to preview another species. Small panes show a quiet strip. Panes of at least 80×24 show the full beach. It is scenery only and records nothing. The commands below describe the intended first release.

## A first session

```sh
buddy hatch --name Levey
buddy learn git-summary
buddy run git-summary
buddy status
```

Hatching defaults to `sprout`. There is one species for each of the five elements: `glint` (metal), `sprout` (wood), `ripple` (water), `ember` (fire) and `pebble` (earth). Select one with `--species` on the first hatch. The choice persists across restarts.

Inside a Git repository, Levey reports the branch and counts of staged, unstaged, untracked and conflicted paths. The first successful run earns experience and advances mastery of that skill. Open another terminal and Levey remembers the result of that work through its progression.

The planned `buddy watch` view shows the pet in a separate terminal pane. Scripts and agents can request compact JSON without animation. The first skill runs locally without an LLM. Whether delegation saves tokens depends on the workflow and will be measured.

## Design guide

- [Roadmap and acceptance criteria](docs/roadmap.md)
- [Architecture](docs/architecture.md) and [domain model](docs/domain-model.md)
- [Progression](docs/progression.md) and [skill execution](docs/skills.md)
- [Claude Code, Codex and MCP integration](docs/agent-integration.md)
- [Contributing](CONTRIBUTING.md) and [agent instructions](AGENTS.md)

Released under the [MIT license](LICENSE).
