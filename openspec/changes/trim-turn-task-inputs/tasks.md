# Tasks

Fast lane. Version 0.40.2. No changes to public types, behavior or task scheduling.

- [ ] 1. Give the lease keeper and overtime warning only the identity and fencing values
  each uses. Preserve observer, tracing, cancellation and error behavior. Confirm by inspection
  and record in the handoff the count of full Claim clones per ordinary turn before and after.
  Run the runtime lease, shutdown, turn structure, observer and remote worker tests.
- [ ] 2. Update CHANGELOG and docs-handoff.md, retaining the batch version. Verify with
  `cargo fmt --all --check`, `cargo clippy -p cicada --all-targets --all-features -- -D warnings`,
  `cargo test -p cicada --all-features` with PostgreSQL and
  `openspec validate trim-turn-task-inputs --strict`. The batch gate owns workspace checks.
