# Contributing

Choose a small outcome from the [roadmap](docs/roadmap.md). Describe how a user can verify it, which interfaces change and how failures behave.

For documentation changes, check relative links, command spelling and consistency across the specs. Clearly distinguish planned behavior from released features.

Once the Cargo package exists, run the following for Rust changes.

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
```

For changes to `claude-mod/`, run these with a current Claude Code. The tests take up to a minute and a half.

```sh
claude plugin validate claude-mod
claude plugin test claude-mod
```

Type-check it as well. Claude Code writes the types into `claude-mod/.claude-plugin/types/` when an interactive session loads the mod with `claude --plugin-dir claude-mod`. Git ignores them. Then run `npx -p typescript tsc -p claude-mod`.

The tests replay output of the real binary. When the stream or the answer of `buddy open` changes, build it and run `python3 claude-mod/tests/record.py > claude-mod/tests/recorded.ts`.

Never add a pet you do not own to the repository, or anything made from it. Tests draw their own sprite sheets.

Use isolated fixtures for integration tests. Include a reproducible example for terminal changes and sanitized input/output for agent adapters. Call out migrations, permission changes and any checks you could not run in the PR.
