# Tasks

Normal lane, in the version the change loop names (0.27.0, with `flow-ends` and `flow-request-target`). Follow
`design.md`; the specs are `specs/turn-observer`, `specs/scheduler` and `specs/container-actor`. No ADR.

- [x] 1. **`CopyHeaders`.** In `cicada::observer`: `CopyHeaders::new(names)` checking each name with the header limits
  and returning an error for a bad one; a `TurnObserver` that adds each named header of the turn's message with
  `Sends::All` (decision 1). Verify: unit tests for a send, a timer, a send's own value, an absent name and a refused
  name; a worker parity test over HTTP; `cargo test -p cicada`.
- [x] 2. **The scheduler and the container actor.** The scheduler's `Tick`, `Run` and target send, and the container
  actor's outcome and progress sends, carry the turn's correlation id (decisions 2 and 3). If a message type's doc
  comment changes, regenerate with `CICADA_UPDATE_CONTRACTS=true cargo test --workspace` and commit what it writes.
  Verify: the scenarios of `specs/scheduler` and `specs/container-actor` on virtual time, plus a schedule with
  `CopyHeaders` that keeps `work-id`; `cargo test -p cicada-actors`, `cargo test -p cicada-containers --all-features`.
- [ ] 3. **Changelog and docs handoff.** The unreleased section of `CHANGELOG.md`: Added `CopyHeaders`, Changed the
  scheduler's and container actor's correlation ids. `docs-handoff.md` carries the items of "Docs this breaks". No edit
  to `README.md`, `AGENTS.md` or the handwritten docs. Verify: `cargo test -p cicada-examples --doc` and `--test docs`.
- [ ] 4. **Finishing checks.** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets`,
  `cargo test --workspace`, `openspec validate work-id-header --strict`, commit, then `python3 scripts/gate.py run`.
