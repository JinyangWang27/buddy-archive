# Working on Buddy

Read [the roadmap](docs/roadmap.md) and the specification for the feature you are touching. Check the current implementation before relying on a proposed command.

- Keep each change focused on one observable behavior. Preserve unrelated edits and check for concurrent changes before modifying shared interfaces.
- Keep domain rules deterministic. Supply time, identifiers and randomness from outside the domain. Keep storage, terminal and host APIs behind application boundaries.
- Share command handlers across interfaces. Keep machine output free of animation and diagnostics.
- Add regression tests for changed behavior. Use temporary data directories and fixture repositories. Never use personal agent histories, credentials or live accounts in tests.
- Update affected specs alongside code. Record consequential changes to architectural decisions in `docs/decisions/`.
- Follow [the contribution checks](CONTRIBUTING.md). Report which checks ran and any gaps.
