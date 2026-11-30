# Tasks

Normal lane. Version: 0.29.0, set as builder.md (Version) says. Follow `design.md` and ADR 0085; the
spec is `specs/container-actor/spec.md`.

- [x] 1. **The message and the state.** `cicada-containers` depends on `cicada-actors` (decision 7);
  `ContainerMsg::StartWithReply { reply: ReplyTo<ContainerEnd> }` and `ContainerState::reply` (absent is none; a state
  with both `target` and `reply` does not decode), with rustdoc. Verify: wire tests in
  `crates/cicada-containers/tests` (a 0.28 state decodes, both fields refused, the message sample of
  `StartWithReply`); the dependency-tree check still passes (`cargo test -p cicada-examples --test docs` if it holds it,
  else the script the gate runs for it).
- [x] 2. **Sending the end through the route.** Where `record` and a late start call `deliver` (ADR 0057), send through
  the route with `ReplyTo::send` in the same commit; a refused send is saved `undelivered`; a store error fails the
  turn; no progress for a route; correlation as today. Verify: `crates/cicada-containers/tests/actor.rs` on virtual
  time with a test flow: the flow's wait returns `exited` 0 with logs `done`; with an `OutputStore` the reply comes
  once after collection with `outputs`; `Stop` then `StartWithReply` replies `stopped` with no container; an
  unregistered run type saves `undelivered` and `Remove` still removes; the correlation id is the last arming message's.
- [x] 3. **One caller.** The first route is saved; the same route re-arms only, and on an ended container sends the
  saved end again; another route, a `Start` after a route, and a route after a target `Start` fail for good and change
  nothing (decision 4). Verify: one test per scenario of the second requirement, in `actor.rs`.
- [x] 4. **Contract, changelog, handoff, ADR.** Regenerate `crates/cicada-containers/tests/contracts/test.container.json`
  (`CICADA_UPDATE_CONTRACTS=true`); a BREAKING line under `## 0.29.0 — unreleased` in `CHANGELOG.md` (every container job
  type's contract hash changes; Rust adds a `ContainerMsg` arm and `reply: None`); `docs-handoff.md` from the design's
  "Docs this breaks"; ADR 0085 stays Proposed. No edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify:
  `cargo test -p cicada-containers --all-features`.
- [x] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy -p cicada-containers
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada-containers --all-features`;
  `cargo test -p cicada-examples`; `openspec validate container-start-reply-route --strict`; commit.
