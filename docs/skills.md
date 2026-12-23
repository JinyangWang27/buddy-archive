# Skills and execution

**Planned for after v0.1.** Nothing here is implemented. See the [roadmap](roadmap.md#after-v01).

A Buddy skill is a named operation with a stable ID, version, input schema, result schema and required permissions. A host skill written in natural language can explain how to invoke it. Instructions that require reasoning still need a model or a person.

## First skill

Prefer structured test-failure extraction. Test output is long and mostly noise, so an agent has more to gain from a compact result than from a Git summary. This is an assumption. [Measure it](agent-integration.md#measuring-delegation) before claiming savings. The skill still needs its own specification.

## Reference skill — git-summary

This specification stays as the example of how precise a skill contract must be.

`buddy learn git-summary` enables the bundled implementation. It performs no download. `buddy run git-summary` inspects the current workspace. MCP requests require a matching [local workspace grant](agent-integration.md#mcp-and-workspace-grants). Both routes use the same handler.

Example output for `buddy run git-summary --json`:

```json
{
  "branch": "main",
  "staged": 2,
  "unstaged": 1,
  "untracked": 3,
  "conflicted": 0
}
```

- Count paths. A partially staged file contributes to both staged and unstaged totals. Count a rename once. Count conflicts separately and exclude ignored files.
- Use a null branch for detached HEAD. An unborn branch retains its name.
- Return a typed failure for paths outside a repository, denied access or unavailable skills. Use a nonzero CLI exit status and grant no XP.
- Keep the result compact. Omit paths, diffs, remote URLs and raw logs. Use machine-readable Git output that handles unusual filenames. Avoid shell interpolation, network access and optional index writes.

## Inspection contract

Use the counting semantics of `git status --porcelain=v2 -z --untracked-files=all --find-renames=50% --ignore-submodules=all`. Expand untracked directories into individual files. Override user and repository defaults for untracked mode, rename detection and threshold. Exclude submodule changes and never descend into submodules. Apply the worktree's ignore rules. The command describes expected output, not a safe way to inspect arbitrary repositories.

For both CLI and MCP, use an in-process reader that cannot launch external helpers. Disable filesystem monitors, hooks, external diff drivers, lazy network fetches and external filters. Reject unsupported clean or process filters with `unsupported_repository` before comparing content. Ignore configuration includes outside the authorized scope. If the backend cannot enforce these limits, fail closed. Never fall back to an unrestricted Git subprocess.

Test with harmless sentinel fixtures for fsmonitor, clean and process filters, and a nested submodule. Verify no helper ran, no submodule was inspected and rejected runs earned no XP. Run the same nested untracked files and staged rename fixture with conflicting user settings (`status.showUntrackedFiles=no`, `status.renames=false`) and assert identical counts.

## Extension policy

The first version accepts only bundled operations. Before enabling third-party executables, downstream MCP tools or model-backed workflows, define how each implementation enforces workspace, network, credential and background execution permissions. Reject unsupported restrictions. Declared permissions alone provide no isolation.

Keep approval local to the device. Never execute downloaded content just because a Buddy learned a skill or acquired a cosmetic item. Treat tool output as untrusted data.
