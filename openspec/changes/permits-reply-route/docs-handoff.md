# Docs handoff for permits-reply-route

Covers `permits-reply-route` and its grouped sibling `placement-reply-route` (ADR 0083, one design, one builder).

Version: 0.31.0 (BREAKING), with `flow-pinned-child` and the other changes of that batch. Refresh the dependency pins
of `docs/how-to/install.md` once it is published.

## What changed

- A flow run holds a permit and a place with one `step.request` and one `step.wait` each (ADR 0091).
  `PermitsMsg::AcquireWithReply { request, reply: ReplyTo<PermitNotice> }` and
  `PlacementMsg::AskWithReply { holder, needs, reply: ReplyTo<PlacementAnswer> }` act as `Acquire` and `Ask` with the
  run as the target. The checked helpers `PermitsMsg::acquire_with(request)` and `PlacementMsg::ask_with(holder,
  needs)` return the builder `step.request` takes, so a bad id or bad needs fail in the flow before anything is sent.
  `Acquire` and `Ask` do not change.
- One answer per route, as the run's `Reply`, with the request's stored headers and correlation id and the pool's retry
  policy: `granted` (in the request's commit, or later from the line through a `Notify`), `refused` (placement: with
  its reason), `cancelled`, or, from the placement pool only, `gone` when the node is declared gone before the run was
  told of its grant. A route never gets `queued`, an audit's `check`, or `gone` after `granted`. A told route holder of
  a gone node is freed and hears nothing.
- New kinds: `PermitNoticeKind::Cancelled` and `PlacementAnswerKind::Cancelled`. A `Cancel` that takes a route's
  waiting request out of the line answers it `cancelled` in that commit, with the request's headers and correlation id
  set on the answer itself. A `Cancel` of an actor request, of a holder or of an unknown request sends nothing.
- A deleted run frees what it holds: the permit pool now watches the run of each route request (`watch_existing` from
  the commit that first records it, unwatched once the run holds and waits for nothing) and, on a `Stopped` the store
  wrote, frees its permits and takes its requests out of the queue. For routes only, this reverses ADR 0058; actor
  requests stay unwatched. The placement pool already did this for every target (ADR 0068).
- A route whose run is the pool itself is refused for good. A message built by hand that the pool refuses for good is
  never answered.
- Repeats keep the first target: a holder is answered `granted` again through it; a waiting route gets nothing,
  whichever message repeats it.
- BREAKING: `PermitHolder`, `WaitingRequest`, `PlacementHolder`, `PlacementAsk` and `PlacementMsg::TellGone` gain
  `reply_request: Option<MessageId>`; their `message_type` becomes `Option<String>`. An entry has exactly one of the
  two; a state with both or neither does not decode; old states with `messageType` only decode. The contracts of
  `cicada.permits` and `cicada.placement` change.

Proof: the flow tests of `crates/cicada-actors/tests/permits.rs` (the `Agent` flow;
`a_flow_with_room_is_granted_in_one_wait`, `a_flow_from_the_queue_gets_no_reply_while_it_waits_and_then_one_grant`,
`a_full_queue_refuses_a_flow_and_records_nothing`, `an_audit_sends_no_check_to_a_flow`,
`a_flow_with_a_bad_request_id_sends_the_pool_nothing`,
`a_repeat_of_a_waiting_route_sends_nothing_and_keeps_its_place_and_route`, `a_route_to_the_pool_itself_is_refused`,
`a_cleanup_withdraws_a_waiting_request_and_its_wait_ends_cancelled`,
`a_grant_that_crossed_the_cancel_reaches_the_cleanup_and_its_release_frees_it`,
`a_cancelled_route_carries_the_headers_and_correlation_id_of_its_request`,
`a_cancel_of_an_actor_request_or_a_holder_sends_nothing`,
`a_deleted_run_frees_its_permit_and_the_next_waiter_is_granted`, `a_deleted_run_leaves_the_queue`,
`a_run_that_releases_its_only_permit_is_unwatched`, `a_stopped_sent_by_a_client_frees_nothing`); the flow tests of
`crates/cicada-actors/tests/placement.rs` (the `Seeker` flow; from `a_flow_is_granted_a_free_place_in_one_wait` to
`a_deleted_route_holder_frees_its_place_for_the_line`, with `gone_frees_a_told_route_holder_without_an_answer` and
`gone_tells_a_route_holder_not_yet_told`); the unit tests and doctests of `acquire_with` and `ask_with` and the
state checks in `crates/cicada-actors/src/permits.rs` and `placement.rs`; `crates/cicada-actors/tests/wire_formats.rs`
and the regenerated `docs/reference/contracts/cicada.permits.json` and `cicada.placement.json`.

## 1. A permit from a flow

**Where.** `docs/guide/actors.md`, `Permit pool`, a new part (for example a paragraph headed **From a flow.**) before
`What frees a permit`.

**Text.** From 0.31.0 a flow run acquires a permit itself, without an actor that relays the notices. Request it with
`PermitsMsg::acquire_with` and wait once; the run gets exactly one answer: `granted` with the grant number, `refused`
when the queue is full, or `cancelled`. It never gets `queued` or an audit's `check`.

```rust
let pool = Permits::named("agent-runs");
let build = PermitsMsg::acquire_with(id).map_err(HandlerError::permanent)?;
let permit = step.request("permit", &pool, build).await?;
let notice: PermitNotice = step.wait("permitted", &permit).await?;
```

In the cleanup, ask what the main code decided and give the permit back:

```rust
let Some(permit) = cleanup.main_request::<PermitNotice>("permit")? else { return Ok(()) };
let notice = match cleanup.main_reply(&permit)? {
    MainReply::Open => {
        cleanup.send("withdraw", &pool, PermitsMsg::Cancel { request: id.into() }).await?;
        cleanup.wait("withdrawn", &permit).await?
    }
    MainReply::Replied(notice) => notice,
    MainReply::Closed => return Ok(()),
};
if let (PermitNoticeKind::Granted, Some(grant)) = (notice.kind, notice.grant) {
    cleanup.send("release", &pool, PermitsMsg::Release { request: id.into(), grant }).await?;
}
```

Both blocks come from the doctest of `PermitsMsg::acquire_with` in `crates/cicada-actors/src/permits.rs` (the
functions `hold` and `give_back`); the tested flow is `Agent` in `crates/cicada-actors/tests/permits.rs`. A guide
doctest needs the hidden `use` lines and a function around each block, as in that doctest. Keep
`.map_err(HandlerError::permanent)`: a plain `?` makes a bad request ID a retried error rather than a failed run.

The `Cancel` answers a waiting request `cancelled` in its own commit, so the cleanup's wait ends with `cancelled`, or
with `granted` when the grant crossed the cancel; then it releases. Answers carry the headers and the correlation id
of the request.

**Caveats.**
- Wait without a deadline. A wait closed by a deadline, or lost in a join of the first, drops a later `granted`, and
  the run then holds that permit until it is deleted. To stop waiting, send `Cancel` and wait on the same request.
- Use one request ID per run instance and attempt. A request that repeats an ID in the books keeps the first target,
  so a second run never hears; so does a run created again at the same address whose request reaches the pool before
  the pool handled the old run's deletion. Draw the ID once in a step, such as a UUID, so the journal keeps it stable
  across replays.
- An operator's `Release` of a grant whose run was not told yet leaves the run's wait open: cancel the run instead.

## 2. What frees a permit: not for a route

**Where.** `docs/guide/actors.md`, `Permit pool`, the paragraph **What frees a permit.**

**Text.** After "A holder deleted after it got its number keeps the permit: …", add: This does not hold for a flow
run that acquired with `acquire_with`: the pool watches the run, and its deletion frees its permit, or takes its
request out of the queue, and grants the next waiter. That happens also when work the run started still runs, such as
a container a run deleted before its cleanup leaves behind (ADR 0085): the pool may then grant past that work until it
ends. Delete a run only after its cleanup, or remove its container too. Rarely, a run deleted and created again at the
same address loses its permit or its queued request to the old run's `Stopped`, even with a fresh request ID, when
that `Stopped` turn is retried after the new run's request.

Also, in the paragraph before it, "`Audit` sends a `check` to every request in the books" becomes "to every request of
an actor in the books (a flow run gets none)".

## 3. A place from a flow

**Where.** `docs/guide/actors.md`, `Placement pool`, a new part (for example **From a flow.**) next to where asks are
described.

**Text.** A flow run asks for a place with `PlacementMsg::ask_with(holder, needs)` and waits once:

```rust
let pool = Placement::named("docker");
let build = PlacementMsg::ask_with(id, ["docker"]).map_err(HandlerError::permanent)?;
let place = step.request("place", &pool, build).await?;
let answer: PlacementAnswer = step.wait("placed", &place).await?;
```

From the doctest of `PlacementMsg::ask_with` in `crates/cicada-actors/src/placement.rs` (function `place`); the tested
flow is `Seeker` in `crates/cicada-actors/tests/placement.rs`, whose `on_cancel` is the placement form of the cleanup
in part 1 (`PlacementMsg::cancel` and `PlacementMsg::release`). Pin the work's actors to `answer.node`, for example
with `Target::pinned_to` (`flow-pinned-child`, same release).

The run gets exactly one answer: `granted` with the grant and the node, `refused` with the reason, `cancelled`, or
`gone` when its node is declared gone before the run was told of its grant. It never gets `queued`. A run that was
told of its grant hears nothing when its node is declared gone later: the pool frees the place, and the run learns
nothing. The pool watches the run as any target, so its deletion frees its place or takes its ask out of the line.
As for every target, a run deleted and created again at the same address can, rarely, lose its entries to the old
run's `Stopped`, even with a fresh holder id, when that `Stopped` turn is retried after the new run's ask.

**Caveats.** The same as part 1: no deadline on the wait, `Cancel` then wait in the cleanup, one holder id per run
instance and attempt drawn once in a step, and cancel the run rather than `Release` a grant it was not told of.

## 4. The architecture row of cicada-actors

**Where.** `docs/architecture.md`, the `cicada-actors` row of the crate table, the permit pool and placement pool parts.

**Text.** For the permit pool, after "frees a grant whose notice never reached its holder", add: "; a flow run acquires
with a reply route (`AcquireWithReply`, ADR 0091) and gets exactly one answer (`granted`, `refused` or `cancelled`,
the last in the commit of the `Cancel` that takes it out of the queue), and the pool watches the run, whose deletion
frees what it holds". For the placement pool, after "so a deleted target frees its places and leaves the line, once",
add: "; a flow run asks with a reply route (`AskWithReply`, ADR 0091) and gets exactly one answer (`granted`,
`refused`, `cancelled`, or `gone` when its node is declared gone before it was told)".

## 5. Upgrade to 0.31.0

**Where.** `docs/how-to/upgrading.md`, a new section `Upgrade to 0.31.0`, in the style of 0.28.1.

**Text.** **Version 0.31.0 changes the contracts of `cicada.permits` and `cicada.placement`.** Each gains a message
variant (`AcquireWithReply`, `AskWithReply`), an answer kind (`cancelled`) and two state fields (`replyRequest`, and
`messageType` becomes optional); the placement pool's `TellGone` changes the same way. Both contract hashes change, to
`sha256:fe4129f0f45e3180c09a213fc756b3b99236bf1b34495620aa63efc9963a5d46` for `cicada.permits` and
`sha256:98521051861bc8f54686784f09fdae832f490aff7b5020c85362c3e67a387f83` for `cicada.placement`. Their type names
are fixed, so a cluster cannot host both versions: upgrade every host of these types in one maintenance window, as in
0.28.1 (link `#upgrade-to-0281`). Stored states decode unchanged.

- Where Rust builds a `PermitHolder`, `WaitingRequest`, `PlacementHolder`, `PlacementAsk` or `PlacementMsg::TellGone`
  by its fields, `message_type: "…".into()` becomes `message_type: Some("…".into())`, with `reply_request: None`; code
  that reads `message_type` reads an `Option<String>`.
- Add a `Cancelled` arm to exhaustive matches on `PermitNoticeKind` and `PlacementAnswerKind`. Actors are never sent
  it.

**Caveats.** Rolling back to 0.30 is a maintenance window too: once a 0.31 node has registered these types, a 0.30
node refuses them, as their contract hashes differ, whether or not a flow holds anything. A pool whose state holds a
flow run's entry (one without `messageType`) does not load on 0.30 at all: let flows release or cancel first. The
store schema, the HTTP API and the guarantees do not change.

## Blocking

None. No guide block builds a holder or a waiting entry by its fields, and the guide's blocks compare kinds with `==`,
so `cargo test -p cicada-examples --doc`, `--test docs` and `--test skill` pass unchanged.

## Status

Checks run on this branch: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings` and
`cargo clippy -p cicada-actors --all-targets --all-features -- -D warnings`, clean; `cargo test -p cicada-actors
--all-features` (880 passed); `cargo test -p cicada-examples --doc` (63 passed), `--test docs` (11 passed) and
`--test skill` (18 passed); `cargo test --workspace` with `CICADA_PG_URL` (4161 passed, 0 failed); `openspec validate
permits-reply-route --strict` and `openspec validate placement-reply-route --strict`, valid. All prose above is
proposed text; none is written yet. The two hashes leave out the schemas' descriptions, so a later doc-comment change
does not alter them; a change to a field or a variant does.
