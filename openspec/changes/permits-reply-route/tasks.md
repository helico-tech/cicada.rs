# Tasks

Normal lane. Version: 0.31.0. Grouped (ADR 0083): these tasks build `permits-reply-route` and
`placement-reply-route`. Follow `design.md` and ADR 0091; the specs are `specs/permit-pool` here and
`../placement-reply-route/specs/placement-pool`. From Factory's agent-run ask of 2026-12-07 (owner: F1, F2 A).

- [ ] 1. **Permits: a route request and its one answer.** Decisions 1, 2, 5 and 7 in
  `crates/cicada-actors/src/permits.rs`: `AcquireWithReply`, the checked `acquire_with` that returns the builder,
  `replyRequest` and the optional `messageType` on holders and waiting requests (exactly one; an old state decodes),
  `granted`/`refused` in the request's commit, the grant from the line through `Notify`, no `queued`, no audit `check`,
  repeats, answers as the run's `Reply` with the pool's options. Rustdoc: no deadline on the wait, Cancel-then-wait
  with `Cleanup::main_reply`, one request ID per run and attempt, an operator's early `Release`. Verify:
  `cargo test -p cicada-actors --lib permits` and virtual-time tests in `tests/permits.rs` with a test flow for the
  scenarios of "A flow acquires a permit with a reply route", "A route request is checked" and the repeat scenario.
- [ ] 2. **Permits: `cancelled` and a deleted run.** Decisions 3 and 6: `PermitNoticeKind::Cancelled` in the Cancel's
  commit with the request's stored headers and correlation id; the watch of each route request's run (the placement
  pool's `follow`, over route requests), freeing on a `Stopped` notification the store wrote, and the unwatch. Rustdoc:
  the risk of a container outliving its deleted run. Verify: tests in `tests/permits.rs` for "A cancelled route request
  is told so", "A deleted run frees its route requests" (a forged `Stopped` included) and the `cancelled` header
  scenario.
- [ ] 3. **Placement.** The same in `crates/cicada-actors/src/placement.rs`: `AskWithReply`, the checked `ask_with`,
  the state fields, one answer, no `queued`, `PlacementAnswerKind::Cancelled` in the Cancel's commit, `TellGone` with
  the route (decision 4): `gone` to a route holder not yet told, nothing to one that was told. Verify: tests in
  `tests/placement.rs` for every scenario of `../placement-reply-route/specs/placement-pool`; the existing actor tests
  pass unchanged.
- [ ] 4. **Contracts.** Regenerate `docs/reference/contracts` with `CICADA_UPDATE_CONTRACTS=true` and commit what it
  writes; extend `tests/wire_formats.rs` for the new variants, kinds, fields and `TellGone`. Verify:
  `cargo test -p cicada-actors --test wire_formats` and `cargo test --workspace` without the variable.
- [ ] 5. **Changelog and handoff.** Lines under the `0.31.0` section of `CHANGELOG.md`, marked breaking (see
  builder.md, Version); `docs-handoff.md` in `openspec/changes/permits-reply-route/` from the design's Docs section,
  for both changes. No edit to `README.md`, `AGENTS.md` or the handwritten docs. Verify:
  `cargo test -p cicada-examples --test docs`.
- [ ] 6. **Finishing checks** (ADR 0083: no gate). `cargo fmt --all --check`; `cargo clippy --workspace --all-targets`;
  `cargo test -p cicada-actors --all-features`; `cargo test -p cicada-examples --doc`; `cargo test --workspace`;
  `openspec validate permits-reply-route --strict`; `openspec validate placement-reply-route --strict`; commit.
