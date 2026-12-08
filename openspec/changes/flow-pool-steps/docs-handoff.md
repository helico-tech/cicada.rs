# Docs handoff for flow-pool-steps

Version: 0.32.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

Built together with `flow-child-helpers` (ADR 0083, one builder, one design); its prose is in
`openspec/changes/flow-child-helpers/docs-handoff.md`.

## What changed

`cicada-actors` gets four pool steps for flows (ADR 0091, no contract change). Each is a fixed sequence of the steps a
flow could write by hand, so the actors guide's recipe becomes these calls.

- `Step::take_permit(id, &Permits) -> Result<PermitNotice, HandlerError>`: saves the request `id`, an
  `AcquireWithReply` whose request ID is the id of the request's own message, then the wait `{id}:wait` without a
  deadline, and returns the pool's one answer as is: `granted` with the grant number, `refused` (queue full) or
  `cancelled`. Never `queued` or `check`. No `fresh_id` step: the runner draws the message id (a UUID) once per new
  request entry and replay keeps it, so it is unique per run instance and attempt, a new life at the same address
  included. The pool's books show the same value as `request` and `replyRequest`.
- `Step::take_place(id, &Placement, needs) -> Result<PlacementAnswer, HandlerError>`: the same with `AskWithReply`
  (holder id = the request's message id, needs sorted and each once); answers `granted` with grant and node, `refused`
  with its reason, `cancelled`, or `gone`. More than 32 needs, or a bad need, return a permanent error before anything
  is sent, so the main code fails and its cleanup runs (as today's `.map_err(HandlerError::permanent)`).
- `Step::release(id) -> HandlerResult`: after a `granted` answer of the `take_*` step `id` of the same journal, sends
  `Release` with the answer's ID (`notice.request` / `answer.holder`) and grant under `{id}:release`; otherwise saves
  nothing, so a flow may call it on every path. An `id` without a request to a pool and its closed `{id}:wait` earlier
  in the journal fails the turn for good (a code bug, such as `cleanup.release` for a main take); so does a second
  `release` of a granted `id`.
- `Cleanup::give_back(id) -> HandlerResult`, by the main journal alone: nothing with no main entry `id` (cancelled
  before the take) or a main `{id}:release` (the main code released); a main `granted` is released under
  `{id}:release`; `refused`, `cancelled`, `gone` send nothing; with no answer yet (wait not saved, open, or its answer
  kept before it) it sends `Cancel` with the request's message id under `{id}:cancel`, waits without a deadline under
  `{id}:wait`, and releases a `granted` (the grant crossed the cancel) under `{id}:release`.

Step ids: `id` plus the fixed suffixes `:wait`, `:cancel`, `:release`, so `id` is at most 92 characters; a longer or
invalid id fails the turn for good before anything is sent. The suffixes and the request ID choice are stored in saved
journals and never change. `release` and `give_back` pair only with a `take_*` step of the same `id`. With ADR 0093,
`state.selected_reply::<PermitNotice>(id)` reads the answer and `state.at("{id}:wait")` its time.

`PermitsMsg::acquire_with` and `PlacementMsg::ask_with` stay for code that needs its own ID; their rustdoc now points
flows to the new steps.

Proved by, in `crates/cicada-actors/tests/permits.rs` (test flow `Taker`, next to `Agent`, which keeps the
hand-written recipe): `take_permit_is_granted_in_one_wait_under_the_requests_own_id`,
`take_permit_returns_refused_when_the_queue_is_full`,
`take_permit_with_an_id_of_93_characters_fails_for_good_and_sends_nothing`,
`a_new_life_of_a_run_takes_with_another_request_id`, `release_frees_the_permit_and_the_waiting_run_is_granted`,
`release_after_a_refusal_saves_nothing`, `release_without_a_take_fails_for_good`,
`release_and_give_back_name_the_id_of_the_answer`, `give_back_of_a_waiting_request_cancels_it_and_releases_nothing`,
`give_back_releases_a_grant_that_crossed_the_cancel`, `give_back_of_a_held_permit_releases_it_without_a_cancel`,
`give_back_after_the_main_code_released_sends_nothing` and `give_back_before_the_take_sends_nothing`; in
`crates/cicada-actors/tests/placement.rs` (test flow `Placer`, next to `Seeker`):
`take_place_is_granted_with_its_node_under_the_requests_own_id`, `take_place_returns_refused_with_its_reason`,
`take_place_with_33_needs_fails_the_main_code_and_sends_nothing`, `release_after_a_refused_place_saves_nothing`,
`release_of_a_place_frees_it_for_the_line`, `give_back_of_a_held_place_releases_it_without_a_cancel` and
`give_back_after_a_gone_place_sends_nothing`; and the doctests of `Step::take_permit` and `Step::take_place` in
`crates/cicada-actors/src/flow/pools.rs`.

## 1. Permit pool, From a flow: the take

**Where.** `docs/guide/actors.md`, `Permit pool`, the paragraph **From a flow.** and its first Rust block (the
`fresh_id` step, `PermitsMsg::acquire_with`, `step.request("permit", ...)`, `step.wait("permitted", ...)`). The block
still compiles but is stale.
**Text.** Replace the recipe by the helper. For example:

> **From a flow.** From 0.32.0 a flow run takes a permit with one call, `step.take_permit(id, &pool)`
> (ADR 0091): it saves the request `id` and its wait `{id}:wait`,
> without a deadline, and returns the pool's one answer as is: `granted` with the grant number, `refused` when the
> queue is full, or `cancelled`. It never returns `queued` or an audit's `check`. The request ID is the id of the
> request's own message, unique per run instance and attempt and kept by replay, so no step draws one. Give the permit
> back with `step.release(id)` in the code that took it, which saves nothing unless the answer was `granted`:

```rust
let notice = step.take_permit("permit", &Permits::named("agent-runs")).await?;
if notice.kind != PermitNoticeKind::Granted {
    return Err(HandlerError::permanent(format!("no permit: {:?}", notice.kind)));
}
step.run("work", |_key| async move { Ok(task) }).await?;
step.release("permit").await?;
```

This is the body of the doctest of `Step::take_permit` in `crates/cicada-actors/src/flow/pools.rs` (its `run`).

**Caveats.** `id` is at most 92 characters: the helpers add `:wait`, `:cancel` and `:release`. These ids and the request
ID choice are stored in saved journals and never change. Code moved from the hand-written recipe to the helpers
changes its step ids: drain its running runs or give it a new type name. `PermitsMsg::acquire_with` stays for code
that needs its own request ID. With ADR 0093, `state.selected_reply::<PermitNotice>("permit")` reads the answer and
`state.at("permit:wait")` its time.

## 2. Permit pool, From a flow: the cleanup

**Where.** `docs/guide/actors.md`, `Permit pool`, the sentence "Keep `.map_err(HandlerError::permanent)` ... give the
permit back:" and the second Rust block (`main_request`, `main_result::<String>("permit-id")`, `main_reply`, the
`withdraw` send and wait, the `release` send). Stale too.
**Text.** For example:

> In the cleanup, `cleanup.give_back(id)` gives back what the main code took, deciding
> by the main journal alone: nothing when the run was cancelled before the take or the main code released; a
> `Release` of a main grant; and when the main code had no answer yet, a `Cancel` under `{id}:cancel`, a wait under
> `{id}:wait`, which ends `cancelled`, or `granted` when the grant crossed the cancel, and then a `Release`.
> `release` and `give_back` pair only with a `take_*` step of the same `id`; a `release` in the cleanup of a main take
> fails for good: use `give_back`.

```rust
async fn on_cancel(&self, cleanup: &mut Cleanup, _task: String) -> HandlerResult {
    cleanup.give_back("permit").await
}
```

From the same doctest of `Step::take_permit`.

## 3. Permit pool, the pointer to the recipe

**Where.** `docs/guide/actors.md`, `Permit pool`, the sentence "The rustdoc of `PermitsMsg::acquire_with` has both
parts, and the flow `Agent` in `crates/cicada-actors/tests/permits.rs` tests them." (the link stays
valid; the sentence is stale).
**Text.** Point to the rustdoc of `Step::take_permit` and `Cleanup::give_back`, and to the test flow `Taker` in the
same `permits.rs`; `Agent` stays there as the hand-written recipe with a request ID of its own. The three cautions
below the paragraph stay; the first ("Wait without a deadline") is what the helper does, and the second ("one request
ID per run instance and attempt") holds by construction for the helper and stays for `acquire_with`.

## 4. Placement pool, From a flow

**Where.** `docs/guide/actors.md`, `Placement pool`, the paragraph **From a flow.** and its Rust block
(`PlacementMsg::ask_with`, `step.request("place", ...)`, `step.wait("placed", ...)`), and the sentence "The cleanup is
the one of the permit pool with `PlacementMsg::cancel(holder)` and `PlacementMsg::release(holder, grant)`; see the flow
`Seeker` ...".
**Text.** For example:

> **From a flow.** From 0.32.0 a flow run takes a place with `step.take_place(id, &pool, needs)`: as `take_permit`,
> with the holder id the request's own message id. Bad needs fail the main code before anything is sent, so its
> cleanup runs.

```rust
let answer = step.take_place("place", &Placement::named("runners"), ["docker"]).await?;
let (PlacementAnswerKind::Granted, Some(node)) = (answer.kind, answer.node) else {
    return Err(HandlerError::permanent(format!("no place: {:?}", answer.kind)));
};
```

From the doctest of `Step::take_place` in `crates/cicada-actors/src/flow/pools.rs`. Then: "`step.release(id)` gives
the place back, and `cleanup.give_back(id)` in the cleanup, as for a permit; a `gone` answer leaves nothing to give
back. See the test flow `Placer` in `crates/cicada-actors/tests/placement.rs`." The paragraph on the
answers (`granted` ... `gone`, pin to `answer.node`, a told run hears nothing of a later gone) and the cautions stay;
`PlacementMsg::ask_with` stays for code that needs its own holder id.

**Caveats.** As in 1: 92 characters, fixed suffixes, step ids change when code moves from the recipe.

## Blocking

None. No doctest, link, guarantee row or skill route breaks: nothing is removed or renamed. The three recipe blocks of
the actors guide keep compiling but are stale.

## Status

Checks run on the branch, all passing: `cargo test -p cicada-actors --test permits` (61), `--test placement` (92),
`--test flow_request` (22), `--lib flow` (77) and the doctests of the new items; the finishing checks of task 6:
`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p cicada-actors
--all-features` (942 passed), `cargo test -p cicada-examples --doc` (67), `cargo test -p cicada-examples --test docs`
(11), `cargo test --workspace` with PostgreSQL (4270 passed, 0 failed), and `openspec validate --strict` of both
changes. All the text above is proposed; no prose is written yet.
