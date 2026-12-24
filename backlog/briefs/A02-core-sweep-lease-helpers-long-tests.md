# A02 — Core: sweep at start, lease helpers end with their turn, long test runs

Source: audit 2026-12-24, findings 2, 16 and 19. Finding 19 is reproduced by a test.

## 1. Old records are never removed on a node that restarts often

`crates/cicada/src/runtime/system.rs:791-802` is the only caller of `sweep_expired` outside tests:

```rust
loop { sleep(interval).await; store.sweep_expired() … }
```

The default interval is one hour. A node that never stays up for an hour never sweeps: outcomes grow without limit,
and payloads marked for removal stay on disk. That is every developer's machine and every node that is deployed often.

**Change.** Sweep first, then sleep.

## 2. If the code after a handler panics, the actor stays leased

`crates/cicada/src/runtime/executor.rs:444-468` and `:526-542` start two helper tasks for a turn, one that renews
the lease and one that watches the turn's time. They are plain `JoinHandle`s, aborted only after `finish` returns.
If the turn's task panics after the handler, the renewing task runs for ever and no node can take the actor until
the process restarts. No such panic is known today.

**Change.** Hold both in the `AbortOnDrop` wrapper that `crates/cicada/src/projection/runner.rs:323-330` already has.
Move the wrapper to a place both can use.

## 3. `advance_time_by` in tests fails after 10,000 turns in total

`crates/cicada/src/testing/harness.rs:222-262`: each step of `advance_time_by` calls
`run_until_idle_max(DEFAULT_MAX_TURNS - turns)`, so the limit counts over the whole call. Two days of a ten-second
timer panics at line 230 with "Not idle after 0 turns; an actor may be sending to itself without delay", which is
untrue.

**Change.** Give each step the full `DEFAULT_MAX_TURNS`. The limit exists to catch an actor that sends to itself
without a delay within one instant; that case must still panic with its message.

**The failing test** (with the tests of `cicada-test` or of the harness):

```rust
struct TickerActor;   // Ref "ticker", message Tick, state { ticks: u64 }
impl Actor for TickerActor {
    type Ref = Ticker;
    type State = TickerState;
    async fn handle(&self, turn: &mut Turn<Self>, _message: TickerMsg) -> HandlerResult {
        turn.state_mut().ticks += 1;
        turn.send_self_with(TickerMsg::Tick, SendOptions::new().delay(Duration::from_secs(10)))?;
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn two_days_of_a_ten_second_timer() {
    let test = TestActors::builder().with(|n| n.host(TickerActor)).build().await.unwrap();
    let ticker = Ticker { id: "t".into() };
    test.create(&ticker, &TickerState::default()).await;
    test.send(&ticker, TickerMsg::Tick).await;
    let turns = test.advance_time_by(Duration::from_secs(2 * 24 * 3600)).await;
    assert!(turns > 17_000, "{turns}");
}
```

## Done when

- [x] A test on virtual time: a node starts on a store that holds an expired outcome, and the record is gone before
      one sweep interval has passed.
- [x] A test shows that dropping the turn's guard ends the renewing task: the lease is not renewed after the drop.
- [x] The ticker test passes, and a test still shows the panic for an actor that sends to itself without a delay.

## Check

```sh
cargo test -p cicada --all-features
cargo test -p cicada-test --all-features
```

## Out of scope

The sweep interval's default. Finding a real panic path after a handler.
