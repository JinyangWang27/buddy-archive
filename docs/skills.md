# Skills and execution

A Buddy skill is a named operation with a stable ID, version, input schema, result schema and required permissions. A host skill written in natural language can explain how to invoke it. Instructions that require reasoning still need a model or a person.

## First skill — git-summary

`buddy learn git-summary` enables the bundled implementation. It performs no download. `buddy run git-summary` inspects the current workspace. The MCP adapter supplies an explicit authorized workspace. Both routes use the same handler.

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
- Return a typed failure for missing Git, paths outside a repository, denied access or unavailable skills. Use a nonzero CLI exit status and grant no XP.
- Keep the result compact. Omit paths, diffs, remote URLs and raw logs. Use machine-readable Git output that handles unusual filenames. Avoid shell interpolation, network access and optional index writes.

## Extension policy

The MVP accepts only bundled operations. Before enabling third-party executables, downstream MCP tools or model-backed workflows, define how each implementation enforces workspace, network, credential and background execution permissions. Reject unsupported restrictions. Declared permissions alone provide no isolation.

Keep approval local to the device. Never execute downloaded content just because a Buddy learned a skill or acquired a cosmetic item. Treat tool output as untrusted data.
