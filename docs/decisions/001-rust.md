# 001 — Rust and terminal interfaces

**Status** Proposed

Buddy needs a scriptable command, an optional animated view and a shared execution path for agents.

Use one Rust package with clap for commands and Ratatui with Crossterm for the terminal view. Keep rendering independent of command handlers. Ship platform-specific binaries and document any external requirements.

This requires explicit terminal restoration, input handling and resize tests. Keep a plain text path for environments without interactive terminal support.
