# Contributing

Choose a small outcome from the [roadmap](docs/roadmap.md). Describe how a user can verify it, which interfaces change and how failures behave.

For documentation changes, check relative links, command spelling and consistency across the specs. Clearly distinguish planned behavior from released features.

Once the Cargo package exists, run the following for Rust changes.

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
```

Use isolated fixtures for integration tests. Include a reproducible example for terminal changes and sanitized input/output for agent adapters. Call out migrations, permission changes and any checks you could not run in the PR.
