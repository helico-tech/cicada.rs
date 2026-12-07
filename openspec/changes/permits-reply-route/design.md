# Design

A flow as the caller of the permit pool and the placement pool. Siblings grouped by ADR 0083: this design and its
`tasks.md` cover `permits-reply-route` and `placement-reply-route` (same crate, same protocol, one builder). ADR 0091
records the decision. The owner approved the ask (F1) and the reply type (F2 A) on 2026-12-07; Factory agreed to the
shape the same day.

## Decisions

1. **New variants next to the old ones**, as ADR 0085 did for the container actor:
   `PermitsMsg::AcquireWithReply { request, reply: ReplyTo<PermitNotice> }` and
   `PlacementMsg::AskWithReply { holder, needs, reply: ReplyTo<PlacementAnswer> }`. Each acts as `Acquire` or `Ask`
   in every way not named below. **Checked helpers return the builder** that `step.request` takes, so bad input fails
   in the flow before anything is sent, not in the pool where the run would never hear of it:

   ```rust
   let permit = step.request("permit", &pool, PermitsMsg::acquire_with(&id)?).await?;
   let notice: PermitNotice = step.wait("permitted", &permit).await?;
   ```

   `PermitsMsg::acquire_with(request) -> Result<impl FnOnce(ReplyTo<PermitNotice>) -> PermitsMsg + Send,
   InvalidPermits>`, and `PlacementMsg::ask_with(holder, needs)` the same, with the needs sorted, each once. They check
   what `acquire` and `ask` check. A message built by hand is still refused for good by the pool, and the rustdoc says
   the run then never hears. Not taken: `ReplyRoute` (neither payload has a type tag, so an actor route cannot work,
   and widening it later changes the contract hash again, ADR 0085); an optional field on `Acquire`/`Ask` (two shapes
   in one variant); infallible helpers (a typo'd id leaves the main wait and the cleanup's wait open for good).
2. **One answer per route, and the wait has no deadline.** A run keeps only the first reply to a request (ADR 0044),
   and a closed wait keeps no later reply. So a route gets exactly one of: `granted`, `refused`, `cancelled` (decision
   3), or, from the placement pool only, `gone` when its node is declared gone before it was told of its grant
   (decision 4). `granted` and `refused` go out in the request's commit, as for an actor target. A queued route request
   gets nothing then; its grant from the line goes out later through the existing `Notify`. A route never gets
   `queued`, an audit `check`, or a `gone` after its `granted`. The rustdoc says the wait for the answer takes no
   deadline: a wait closed by a deadline or lost in a first-of join drops a later grant, which the run then holds until
   it is deleted. To stop waiting, send `Cancel` and wait on the same request. An operator's `Release` of a grant whose
   holder was not told yet (`notified: false`) leaves a route's wait open. The rustdoc and the guide tell operators to
   cancel the run instead. Answers to a route go as the run's `Reply` (`ReplyTo::encode`), with the pool's retry policy
   and the request's stored headers and correlation id (`headers::step_options`). For `cancelled` they go on the answer
   itself (a header the send sets wins over `CopyHeaders`); the two header requirements name it.
3. **`cancelled`, in the Cancel's commit.** Both kind enums gain `Cancelled`. A `Cancel` that takes a route's waiting
   request out of the line answers it `cancelled` in its own commit. A cleanup then sends `Cancel` and waits on the
   main request: it gets `cancelled`, or `granted` when the grant crossed the cancel, which it releases. The guidance
   uses `Cleanup::main_reply`: `Open` means send `Cancel`, then wait; `Replied(granted)` means `Release`; `refused` or
   `cancelled` means nothing to do. A wait on a request a closed main wait names is refused. A `Cancel` of a
   holder or of an unknown request changes nothing and sends nothing, as today. Actor requests get no `cancelled`. This
   is the one notice outside an answer to an `Acquire` that does not go through a `Notify` (ADR 0058): the request
   leaves the books in that commit, so a later `Notify` would find nothing to tell. If the run is gone at that commit,
   the Cancel fails (cause `commit`) and the state stays; the run's `Stopped` then frees the request (decision 6). Not
   taken: a new self-message carrying the route (one more message kind for a case `Stopped` covers).
4. **`gone` for a placement route not yet told.** `Gone` frees the places of the node's route holders. A route holder
   whose `granted` has not committed (`notified: false`) gets `gone` through a `TellGone`, as an actor holder does:
   that is its one answer. A route holder that was told gets nothing. `TellGone` gains `replyRequest`, and its
   `messageType` becomes optional, as in decision 5.
5. **State.** Holders and waiting requests of both pools gain `replyRequest: Option<MessageId>`: the id of the run's
   request message. With it, `to` is the run, and answers go to it as `Reply` to that request. `messageType` becomes
   `Option<String>`, absent for a route. Each entry has exactly one of `messageType` and `replyRequest`; a state with
   both or neither does not decode. Not taken: a whole `ReplyTo` field (repeats `to`); an enum for the target (a
   larger Rust break for the same wire).
6. **A deleted run frees what it holds**, which reverses ADR 0058 for routes only. The permit pool watches the run of
   each route request with `watch_existing` from the commit that first records it, and unwatches it at the end of the
   turn after which the run holds and waits for nothing: the placement pool's `follow`, over route requests only. A
   `Stopped` notification the store wrote (`turn.message().notification`, as in the placement pool) of a watched run frees its route permits, takes its route requests out of the line, and lets
   the next waiters be granted. ADR 0058 keeps a deleted holder's permit because its outside work may still run. That
   risk stays: a run deleted while its container runs (ADR 0085 leaves the container) lets the pool grant past the
   work that still runs, until that container ends. The placement pool already frees on deletion (ADR 0068), and a
   deleted run runs no cleanup, so nothing else would ever free its permit (Factory's ask). ADR 0091, the rustdoc and
   the guide say so: delete a run only after its cleanup, or remove its container too. Actor requests stay unwatched.
   A route whose run is the pool itself is refused for good in both pools.
7. **Repeats** follow today's rule: a repeated request keeps the first target. A holder is answered `granted` again
   through the first target; a waiting route request gets nothing, whichever message repeats it (`Acquire`, `Ask` or a
   `…WithReply`). So a route that reuses a request ID in the books, of an actor or of another run, never gets an
   answer: the rustdoc says to use one ID per run and attempt.
8. **Contracts.** Both contracts change: a variant, a kind, two state fields, and `TellGone`. `docs/reference/contracts`
   is regenerated (`CICADA_UPDATE_CONTRACTS=true`), and `tests/wire_formats.rs` checks the new shapes. No
   `#[non_exhaustive]`: the crate uses it nowhere.

## Tests

Virtual-time tests with `TestActors`, a test flow requesting from each pool:

- **Waiting and the line:** at capacity 1 (one place), a second run's request waits with no reply. It is granted in one
  wait after the first releases. A full line answers `refused` (placement: with its reason).
- **Cancel:** a cleanup's `Cancel` of a waiting route request ends the main wait with `cancelled`, carrying the
  request's headers and correlation id. A grant that crossed the cancel reaches the cleanup as `granted`, and its
  `Release` frees it.
- **Answers a route never gets:** permits send no `check` to a route request in an `Audit`. Placement sends no `gone`
  to a route holder that was told, and still frees its place.
- **Gone before told:** a placement route holder granted from the line and declared gone before its `Notify` ran gets
  `gone` as its one answer.
- **A deleted run:** it frees its permit, or its place in the line, and the next waiter is granted; the pool unwatches
  a run that holds nothing.
- **Helpers:** `acquire_with` and `ask_with` refuse an id out of bounds (and placement too many needs) before anything
  is sent.
- **Bad state:** an entry with both or neither of `messageType` and `replyRequest` does not decode; an old state with
  `messageType` only decodes.
- **A forged `Stopped`** from a client frees nothing.
- **Actors unchanged:** the existing actor tests pass unchanged.

## Docs

No doctest, link, guarantee row or skill route breaks: the guide's blocks compare kinds with `==` and build no holder.
The handoff asks for:

- a "from a flow" part in the permit and placement sections of the actors guide: the helpers, one answer, no
  deadline, `Cancel` then wait in the cleanup, and what deletion frees;
- `docs/guide/actors.md`, "What frees a permit" ("a holder deleted after it got its number keeps the permit"): not for
  a route;
- the `cicada-actors` row of `docs/architecture.md` (permit and placement pools): routes, `cancelled`, a deleted run;
- the upgrade guide: the `message_type` type, the new kinds and fields, and the contract hashes of the two fixed type
  names. A mixed-version cluster cannot host both contracts, so nodes upgrade in one maintenance window, as in 0.28.1.
