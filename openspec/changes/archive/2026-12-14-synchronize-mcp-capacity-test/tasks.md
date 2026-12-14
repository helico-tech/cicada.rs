# Tasks

Fast lane, tests only. Version 0.40.2 is still unreleased.

- [x] 1. In `crates/cicada-sandbox/tests/mcp.rs` synchronize the capacity test on the upstream
  observations and the waiter. Keep the existing gate closed until both conditions hold. Keep
  exact assertions and a bounded failure with a useful count. Avoid fixed delays. Demonstrate
  the race with deliberately delayed upstream observation in an uncommitted local experiment,
  verify the fix under the same conditions, and remove temporary instrumentation.
- [x] 2. Run the fixed test at least 50 times, the whole MCP test file, `cargo fmt --all --check`,
  `cargo clippy -p cicada-sandbox --all-targets --all-features -- -D warnings`,
  `cargo test -p cicada-sandbox --all-features` and `openspec validate synchronize-mcp-capacity-test --strict`.
  Add the docs handoff and a short test-only changelog entry. Retain all batch versions and notes.
  No production edits. The batch gate owns workspace and Docker checks.
