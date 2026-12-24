# A04 — The scheduler keeps a due slot; the supervisor counts restarts in any window

Source: audit 2026-12-24, findings 3 and 18. Both reproduced by tests.

## 1. The scheduler can skip a run

`Scheduler::ensure` (`crates/cicada-actors/src/scheduler.rs:55-78`) sends `Update` and `Start` at every boot. Both
end in `schedule.next(turn.now())` followed by `rearm`, which cancels the armed tick (`scheduler.rs:255-360`; the
lines that matter are 269-272 and 336-353). If one of them is queued before a slot and handled after it, the tick
that is already due is cancelled and the next slot is counted from now. A nightly job is skipped without a trace
when a node boots just before its time.

**Change.** When a tick is armed and its time is already at or before now, keep it: it must still run. Skip the
re-arm when the schedule did not change.

**The failing test**, for `crates/cicada-actors/tests/scheduler.rs`, with the helpers that file has. Today the log
is `[]`.

```rust
#[tokio::test(start_paused = true)]
async fn a_start_handled_after_the_armed_tick_came_due_still_delivers_its_slot() {
    let test = node().await; // 00:00:00
    started(&test, note(every(60), "tick")).await; // Tick armed for 00:01:00
    let me = addr(&nightly());
    test.advance_time_by(Duration::from_secs(30)).await;
    test.system().pause_mailbox(&me).await.unwrap();
    test.send(&nightly(), SchedulerMsg::Start).await; // due 00:00:30, ahead of the tick
    test.advance_time_by(MINUTE).await; // 00:01:30: the tick is due behind it
    test.system().resume_mailbox(&me).await.unwrap();
    test.run_until_idle().await;
    assert_eq!(log(&test, "a").await, ["tick"], "the 00:01:00 slot must still deliver once");
}
```

## 2. A very long window turns the supervisor's restart limit off

`crates/cicada-actors/src/supervisor.rs:405-422` counts the restarts inside the window with
`filter(|at| time::add(*at, within).is_ok_and(|end| end > now))`. A window too long to add to a time, such as
`Duration::MAX` for "N restarts ever", makes the addition fail, so no restart is counted and the supervisor restarts
for ever.

**Change.** A window that cannot be added is still open: `.map_or(true, |end| end > now)`.

**The failing test**, for `crates/cicada-actors/tests/supervisor.rs`:

```rust
#[tokio::test(start_paused = true)]
async fn a_window_too_long_to_add_still_counts_every_restart() {
    let test = node().await;
    started(&test, SupervisorState::new().child(child("a", false)).restart_limit(1, std::time::Duration::MAX)).await;
    to_worker(&test, "a", WorkerMsg::Fail).await; // restart 1
    to_worker(&test, "a", WorkerMsg::Fail).await; // one more: give up
    to_worker(&test, "a", WorkerMsg::Fail).await;
    let entry = entry(&test, "a").await;
    assert!(entry.given_up, "limit of 1 restart ever: given up expected, got restarts={}", entry.restarts.len());
}
```

## Done when

- [ ] Both tests pass.
- [ ] A test shows that an `Update` with a changed schedule still moves the next run, and that an `Update` with the
      same schedule leaves the armed tick alone.
- [ ] The other tests of the scheduler and the supervisor pass unchanged.

## Check

```sh
cargo test -p cicada-actors --all-features --test scheduler --test supervisor
```

## Out of scope

Catching up on slots missed while every node was down.
