# Tasks

Normal lane. Version: 0.33.0 (the batch's version: `actor-last-turn`, built at the same time, opens that section; if
it is not in `CHANGELOG.md` when you rebase, add your lines under an `unreleased` `0.33.0` section and say so). Follow
`design.md`; the spec is `specs/flows`. No ADR. From the code reviews of 2026-12-08; renamed from `poll-helper`.

- [x] 1. **The `give_back` fix.** Decision 2: in `crates/cicada-actors/src/flow/pools.rs` the look for a main
  `{id}:release` moves below the check that the main entry `id` is a request to a permit or placement pool; the
  rustdoc of `give_back` keeps saying what it says, checked against the new order. Verify: in
  `crates/cicada-actors/tests/permits.rs`, the two-case test of the design's Tests section (a `taker` run created with
  a ready-made journal as `answered_as` does, a step `permit` with and without `permit:release`, a `Cancel` without a
  `Continue`; the turn fails for good, the pool handles nothing, the run stays `cancelling`), on virtual time
  (`#[tokio::test(start_paused = true)]`, `TestActors`); every scenario of `specs/flows`; the existing `give_back`
  tests of `permits.rs` and `placement.rs` unchanged. Run `cargo test -p cicada-actors --test permits --test placement`.
- [x] 2. **Tests for the gaps.** Decision 3, tests only, on virtual time: in `flow_request.rs`, `cancel_flow` of a main
  request that named an existing run (`Target::existing`) fails for good and sends nothing, and `start_child_in` twice
  for one key with another input keeps the run's first input, journal and route, and the actor gets the first input's
  `FlowDone`; in `placement.rs`, `release` and `give_back` name the holder of the answer, not the request's message
  id (as `release_and_give_back_name_the_id_of_the_answer` in `permits.rs`); in `permits.rs`, the doc comment of
  `two_ensures_at_once_create_one_pool` names the conformance test
  `s3_concurrent_creates_of_one_instance_create_it_once`. Verify: `cargo test -p cicada-actors --test flow_request
  --test placement --test permits`.
- [x] 3. **Rustdoc and comments.** Decision 4: rewrap the ten prose comment lines of `crates/cicada-containers/src`
  over 120 characters that the design lists (code in doc examples, log strings and test JSON stay); the paragraph "One
  process writes a root" of `FolderOutputStore` (`outputs/folder.rs`, about line 58) as the design says; the module
  doc of `crates/cicada-actors/tests/placement_duplicate.rs` on the log capture. Verify: no comment line of
  `crates/cicada-containers/src` over 120 characters but `outputs/memory.rs` 20 (count characters, not bytes);
  `cargo test -p cicada-containers --all-features --doc`; `cargo test -p cicada-actors --test placement_duplicate`.
- [ ] 4. **Changelog and handoff.** A `Fixed` line for `give_back` under the `0.33.0` section of `CHANGELOG.md` (see
  builder.md, Version), naming the test, with the upgrade effect of decision 2: a cleanup in progress that replays a
  misused `give_back` now fails for good and stays `cancelling`; fix the cleanup code, then send a public `Continue`.
  `docs-handoff.md` (template in `.claude/skills/change-loop/builder.md`): the guide's `give_back` text already
  matches, so it asks for the upgrade-guide line of the fix only. No edit to `README.md`, `AGENTS.md` or the guides.
  Verify: `cargo test -p cicada-examples --test docs`.
- [ ] 5. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-actors --all-features`; `cargo test -p cicada-containers --all-features`;
  `cargo test -p cicada-examples --doc`; `cargo test --workspace`; `openspec validate give-back-check --strict`;
  commit. No E2E class: the change touches no HTTP crate, `sample-service/`, `e2e/` or the `serve` and `worker`
  commands.
