# Contributing

Choose a small outcome from the [roadmap](docs/roadmap.md). Describe how a user can verify it, which interfaces change and how failures behave.

For documentation changes, check relative links, command spelling and consistency across the specs. Clearly distinguish planned behavior from released features.

Run the following for Rust changes.

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
```

[CI](.github/workflows/ci.yml) runs these three on Linux, macOS and Windows for every pull request and every push to `main`, with the current stable Rust. The job for Windows may fail without failing the run, because [Windows is not supported yet](README.md#platforms).

CI has no live terminal program, no Rex, tmux or cmux, no Claude Code and no Codex. The tests use stand-ins for them. A test that needs something only one system has carries a `cfg` for it. The checks for `claude-mod/` below are not in CI, so run them yourself.

For changes to `claude-mod/`, run these with a current Claude Code. The tests take up to a minute and a half.

```sh
claude plugin validate claude-mod
claude plugin test claude-mod
```

Type-check it as well. Claude Code writes the types into `claude-mod/.claude-plugin/types/` when an interactive session loads the mod with `claude --plugin-dir claude-mod`. Git ignores them. Then run `npx -p typescript tsc -p claude-mod`.

The tests replay output of the real binary. When the stream or the answer of `buddy open` changes, build it and run `python3 claude-mod/tests/record.py > claude-mod/tests/recorded.ts`.

Never add a pet you do not own to the repository, or anything made from it. Tests draw their own sprite sheets.

Use isolated fixtures for integration tests. Include a reproducible example for terminal changes and sanitized input/output for agent adapters. Call out migrations, permission changes and any checks you could not run in the PR.
