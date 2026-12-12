# Tasks

Normal lane. Version: 0.36.1 (the batch's unreleased version; add to its section). Follow `design.md`; the specs are
`specs/scheduler`, `specs/placement-pool`, `specs/container-actor` and `specs/node-down-alerts`.

- [x] 1. **`cicada-actors`.** Decision 1: the placement pool's `Check`, the member task's `Offer` (`send_with`), the
  scheduler's `Tick` and the node-down monitor's `Poll` with `Retention::REMOVE_ON_DONE`; nothing else of theirs
  changes. Verify: decision 5's tests for each, the scenarios of `scheduler`, `placement-pool` and `node-down-alerts`;
  `cargo test -p cicada-actors --all-features` (the contract checks of `tests/wire_formats.rs` unchanged).
- [x] 2. **`cicada-containers`.** The container actor's `Poll` the same. Verify: the scenario of `container-actor`;
  `cargo test -p cicada-containers --all-features`.
- [x] 3. **Changelog, handoff and finishing checks.** A `Changed` entry naming the five messages and the causes that
  now answer 404; `docs-handoff.md` as the design's Breakage says. `cargo fmt --all --check`; `cargo clippy --workspace
  --all-targets -- -D warnings`; `cargo test -p cicada-examples --test docs` and `--test skill`; `openspec validate
  quiet-timers --strict`. Commit.
