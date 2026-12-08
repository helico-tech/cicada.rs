# Design

Three small additions to `cicada-actors`, grouped by ADR 0083 (same crate, one builder, one review): this design and
its `tasks.md` cover `pool-ensure`, `scheduler-slot` and `member-probe-timeout`. Each change keeps its own proposal,
spec delta and docs handoff. The owner approved them on 2026-12-08 (J7, J8). No guarantee, wire format or actor
contract changes, so no ADR, and no contract hash in `docs/reference/contracts` changes.

## Decisions

### pool-ensure

1. **Signatures as `Scheduler::ensure`.** Any `ActorApi` (ADR 0086), the state built with `new`, `true` when this call
   created the pool, and a refusal is the `ActorApiError` of the create or of a send:

   ```rust
   impl Permits { pub async fn ensure(&self, api: &dyn ActorApi, state: PermitsState) -> Result<bool, ActorApiError> }
   impl Placement { pub async fn ensure(&self, api: &dyn ActorApi, state: PlacementState) -> Result<bool, ActorApiError> }
   ```

   `PermitsState::new` and `PlacementState::new` check the bounds, so `ensure` adds no error. Not taken: bare
   arguments such as `(capacity, max_waiting)` (a second place that checks bounds, and a mapping into `ActorApiError`);
   `&state` (`Scheduler::ensure` takes it by value).
2. **"Exists" is `create` returning `Ok(false)`** (ADR 0086), which leaves the stored state as it is. Then `ensure`
   sends the update without reading the state: a message that changes nothing costs one turn. Not taken: read the
   state and send only what differs (`ActorApi` has no read, and the read would race anyway).
3. **Permits: create, else one `Resize`** with the state's capacity. The existing rule holds: a growth grants to the
   head of the queue; a shrink revokes nothing, so holders over the new capacity keep their permits until they
   release, and new grants wait until fewer hold; 0 pauses the pool. `maxWaiting` is fixed at the create and no
   message changes it: the rustdoc says only that `ensure` keeps the `maxWaiting` the pool was created with. Every node
   start resets the capacity, so a rolling deploy undoes an operator's `Resize { capacity: 0 }` pause, as
   `Scheduler::ensure` undoes an `Update`; the rustdoc and the handoff say so. Not taken: a `Resize` after a create too
   (Factory's code does it; a turn that changes nothing); `maxWaiting` on `Resize` (a contract change nobody asked
   for); advice to delete and create for a new `maxWaiting` (it drops the holders and restarts grant numbers at 1,
   which breaks the fencing of ADR 0058).
4. **Placement: create, else `Configure`, then `Rearm`: two existing messages**, so no new message kind and no
   contract change. `Configure` carries all four settings of the state; unchanged ones change nothing, a new silence
   re-arms the check, and a lower limit removes nothing (the existing rule). `Rearm` always follows, as `Start` does in
   `Scheduler::ensure`: it repairs a lost check, the reason Factory sends it at each start, and does nothing on a new
   pool or one with nothing live. Either order of the two leaves one check armed. Every node start resets the four
   settings, so a rolling deploy undoes an operator's `Configure`; the rustdoc and the handoff say so. The alert
   target, nodes, holders and line of an existing pool stay. **No `Alerts` (Q1, owner 2026-12-08):** the rustdoc says
   a state's `alerts` counts only when `ensure` creates the pool; to change the target later, send
   `PlacementMsg::alerts`. Not taken: one new `Ensure` message (contract change); `Rearm` only for an existing pool
   (one more branch for a no-op); an `Alerts` send when the state names a target (outside the approved scope).
5. **Races.** Two nodes that call `ensure` at once: the store lets one create win (`true`); the other gets `false` and
   sends its update. The pool's mailbox runs the updates one by one: with equal settings the result is the same in
   any order; with different settings the last one handled wins. The rustdoc says to give every node the same
   settings. A pool deleted between the create and the send makes the send fail (`NoSuchInstance`); a failure after
   the create leaves a pool that a repeat of `ensure` updates. Safe to repeat.

### scheduler-slot

6. **`pub const SLOT_HEADER: &str = "cicada-slot"`** in `scheduler`, re-exported at the crate root next to `Scheduler`,
   as every public item of the module is. The `Run` that writes the header already uses it.
7. **`Scheduler::slot(message: &cicada::store::Message) -> Option<Timestamp>`, an associated function**: found next to
   `Scheduler` and `ensure`, no new import, and no bare `slot` at the crate root. In a turn:
   `Scheduler::slot(turn.message())`. Not taken: a free function `scheduler::slot` (its root re-export would be a bare
   `slot`); an associated const `Scheduler::SLOT_HEADER` (the proposal and Factory use a plain const).
8. **Only the form the scheduler writes**, `%Y-%m-%dT%H:%M:%SZ` (UTC, to the second). `slot` parses the header with
   `cicada::time::parse_instant` and accepts the result only when formatting it back with the scheduler's format gives
   the header exactly, and its sub-second part is zero: chrono reads `23:59:60Z` as a leap second that formats back
   the same, and no scheduler writes one. An absent header, or anything else, gives `None`. The rustdoc speaks of "the
   slot a message carries": it reads only the header, not the sender, so a relay or a test may set it, and a node
   whose `CopyHeaders` names `cicada-slot` carries it onward, where `slot` then gives `Some`. Not taken: chrono's
   `parse_from_str` with the writer's format (it accepts `2026-11-13T2:0:0Z`, a `+` year and second 60); any RFC 3339
   form (accepts forms no scheduler writes, so a receiver that keys by the raw header would disagree); a `Result` (a
   receiver needs only slot or no slot); a check that `from` is a scheduler (any sender can send any message; a relay
   would lose the slot).

### member-probe-timeout

9. **`MemberSettings::with_probe_timeout(self, timeout: Duration) -> Result<Self, InvalidPlacement>`** refuses zero,
   as `with_interval` does, and `probe_timeout(&self) -> Option<Duration>` reads it, as `interval()` does. **The
   default is none**: a member waits for its probe as today. Not taken: a fixed default, or the interval (it would drop
   the offers of a slow but working probe in every host that upgrades); allowing zero (every probe would time out and
   the node would never offer).
10. **A timed-out probe counts as `None`**: no offer that round, so the node goes silent at the pool by itself, as for
    a runtime that does not answer. Not taken: offering the last answer (stale places for a runtime that hangs, which
    hides the hang from the pool's silence).
11. **The probe's future is dropped.** The round runs `tokio::time::timeout(timeout, (self.probe)())`; when it elapses
    the future is dropped, which cancels what it awaits, and the next round calls the probe again. One probe runs at a
    time and nothing is left in the background. It uses tokio's clock, so tests run on virtual time. A probe that
    blocks its thread without awaiting cannot be stopped: the rustdoc says so. Not taken: spawning the probe and
    leaving it to run (a hung call per round piles up).
12. **"Log once" is a flag in memory** on `PlacementMember`, as its `logged` duplicate host is: a warning at the first
    timeout after the start or after an answer, with the pool and the timeout; an info line at the first probe that
    completes in time after that, whatever it returns. A restart forgets the flag, so the first timeout after it warns
    again. The member is a task, not an actor: it stores nothing and sends no new message, so no contract changes.
    Not taken: counting only `Some` as an answer (mixes the host's "no room" with a hang).

## Tests

Virtual time with `TestActors`; `ensure` gets `test.system()` as `&dyn ActorApi`.

- **Permits:** a new pool gives `true` and the state. Again with a lower capacity: `false`, holders over it keep their
  permits, and a release grants nobody until fewer hold. A different `maxWaiting` is ignored. Two calls joined at once
  give one `true`.
- **Placement:** a new pool gives `true` and no armed check. Again with a shorter silence and a live node: `false`, the
  new silence, the check re-armed, and the alert target and nodes kept. A purged check is armed again by `ensure`.
- **Slot:** a target records `Scheduler::slot(turn.message())`: the slot for a tick's delivery, `None` for a manual
  `Run`. A unit test: `None` for `tomorrow`, an offset (`+00:00`), a fraction (`.5Z`), an unpadded form
  (`2026-11-13T2:0:0Z`) and a leap second (`23:59:60Z`); the written form reads back.
- **Member:** with a 5 s timeout, a probe that answers in the first round and then never completes: one offer, then
  none, and the pool marks the node silent after its silence time, as in "A runtime that stops answering". Three
  timed-out rounds, then an answer: one warning, then one info line (the log capture of
  `tests/placement_duplicate.rs`). A zero timeout is refused. Without a timeout, a probe that takes a minute still
  offers.

## Docs

No doctest, link, guarantee row or skill route breaks: all three only add API. Each handoff asks for the actors guide:

- **Permit pool**, step 1: set the pool up at every start with `Permits::named(..).ensure(api, PermitsState::new(..)?)`;
  an existing pool is resized (a shrink revokes nothing), `maxWaiting` stays as created, and the last `ensure` handled
  wins. Every node start resets the capacity: a rolling deploy undoes an operator's `Resize { capacity: 0 }` pause.
- **Placement pool**, step 1 and "A lost check": `Placement::ensure` creates, or configures with the four settings, then
  re-arms. Every node start resets the four settings: a rolling deploy undoes an operator's `Configure`. A state's
  `alerts` counts only at the create; change the target later with `PlacementMsg::alerts`.
- **Scheduler**: `SLOT_HEADER` and `Scheduler::slot(turn.message())`, the slot a message carries: `None` for a manual
  `Run` or another form, and `Some` downstream when `CopyHeaders` names `cicada-slot`.
- **The member**: `MemberSettings::with_probe_timeout` replaces "bound a probe that may hang with a timeout of your
  own": no offer on a timeout, one warning and one recovery line, and a probe must await rather than block.
