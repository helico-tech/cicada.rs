# A01 — Bulk retry never sends a message twice

Source: audit 2026-12-24, finding 1. Reproduced by a test.

## Problem

`retry messages --prefix …` (`ActorSystem::bulk_retry` with `BulkSelection::Filter`,
`crates/cicada/src/runtime/system.rs:1931-1955`) sends every failed message under a prefix again and skips one that
already has a retry copy. It decides "already retried" with `caused_by(id, 1)`
(`crates/cicada/src/store/sqlite/store.rs:2012-2030`), which sees only pending messages and visible outcomes. A copy
inherits the retention of its original (`system.rs:1848-1864`). With `Retention::REMOVE_ON_DONE` the copy's record is
hidden the moment it ends (`store/support.rs:496-510`, `Keep::Remove => Some(finished_at)`), so the next call sends
the message again. A short `Keep::For` does the same a little later, and the sweep removes the record for good.

Two more faults in the same loop:

- It asks one `caused_by` query per failed outcome.
- Its cursor starts at the beginning on every call, so past 1,000 failures that were already retried it never
  reaches the rest.

ADR 0015 says a bulk retry does not send a message twice. Read it first.

## Change

Decide "already retried" from a fact that lives as long as the failed record itself. Mark the failed outcome when
its copy is accepted, in the same transaction, and leave marked outcomes out of the filter's listing in the query.
That removes the query per outcome and the cursor problem at once.

- The mark is a column on the outcome (for example the copy's message id): an appended migration on SQLite and on
  PostgreSQL, and the same fact in the in-memory store.
- Retrying one message by id (`retry message <id>`) sets the same mark, and a second retry of a marked message is
  answered the way an already retried message is answered today.
- A copy that fails again is a new failed outcome without a mark: it can be retried on its own.

If ADR 0015 or the code shows that this is wrong, stop and report before you build something else.

## The failing test

Put it with the runtime tests of the core (`crates/cicada/src/tests/runtime/`), adapted to the helpers there. It
fails today with `left: (1, 2)`, `right: (0, 1)`.

```rust
struct FlakyActor;
impl Actor for FlakyActor {
    type Ref = Flaky;          // TYPE "flaky", messages Work and Heal
    type State = FlakyState;   // { fail: bool, worked: u32 }
    async fn handle(&self, turn: &mut Turn<Self>, message: FlakyMsg) -> HandlerResult {
        match message {
            FlakyMsg::Work if turn.state().fail => return Err(turn.fail("boom")),
            FlakyMsg::Work => turn.state_mut().worked += 1,
            FlakyMsg::Heal => turn.state_mut().fail = false,
        }
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn a_retry_by_filter_is_not_repeated_once_its_copy_ended_done_without_a_record() {
    let test = TestActors::builder().with(|n| n.host(FlakyActor)).build().await.unwrap();
    let flaky = Flaky { id: "f".into() };
    test.create(&flaky, &FlakyState { fail: true, worked: 0 }).await;
    test.send_with(&flaky, FlakyMsg::Work, SendOptions::new().retention(Retention::REMOVE_ON_DONE)).await;
    test.run_until_idle().await; // Work fails for good
    test.send(&flaky, FlakyMsg::Heal).await;
    test.run_until_idle().await;
    let all = || BulkSelection::Filter { prefix: "flaky/".into(), message_type: Some("Work".into()) };
    let first = test.system().bulk_retry(all()).await.unwrap();
    assert_eq!(first.affected, 1, "the failed Work is retried once");
    test.run_until_idle().await; // the copy ends done; its record is hidden at once
    let second = test.system().bulk_retry(all()).await.unwrap();
    test.run_until_idle().await;
    let state: FlakyState = test.state::<_, FlakyState>(&flaky).await;
    assert_eq!((second.affected, state.worked), (0, 1), "a second call must not send the work again");
}
```

## Done when

- [ ] The test above passes on every store: add the case to the conformance suite
      (`crates/cicada/src/tests/conformance`) so that memory, SQLite and PostgreSQL run it.
- [ ] A test with more failed and already retried messages than one page of the filter shows that a later call still
      reaches and retries the one failure behind them.
- [ ] A test shows that a copy which failed again is retried by the next call, once.
- [ ] The migration is appended, and a database of 0.40.2 opens and keeps its outcomes.
- [ ] The guide text on bulk retry (`docs/operations.md` or `docs/guide/http.md`) says what "already retried" means.

## Check

```sh
cargo test -p cicada --all-features bulk_retry
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features conformance
```

## Out of scope

Bulk cancel. The retention a copy inherits.
