Verdict: ready for tasks

## Blocking findings

None.

## Notes

1. **bollard logs through `log`, not `tracing`** (bollard 0.21.1 depends on `log` 0.4; `docker.rs` lines 1512, 1580, 1738). Its lines reach the filter only through `LogTracer`. `dispatch_record` calls `enabled` with the record's target, so the cap still works. But the tests in design.md only send `tracing` events, so the real path stays untested. Add one test that sends a `log::Record` (target `bollard::docker`, level debug) through `tracing_log::format_trace` inside `with_default`. This needs no global state; `log` and `tracing-log` become dev-dependencies. Decision 4 should also say that `init_logging` keeps `SubscriberInitExt::try_init`, because that call installs `LogTracer`.
2. **Decision 3 vs decision 1.** `And::max_level_hint` takes the smaller of the two hints, and gives `None` if either hint is `None` (`combinator.rs:135`). If the cap is a `filter_fn`, the hint is lost. Settle the design: the cap reports `Some(TRACE)`. Not `Targets`: its prefix match also caps `bollardx`, which goes against "`bollard` or `bollard::`".
3. **Docs not named.** `docs/operations.md:215` (keep `bollard` at `info`) and `:317` (Logs) need the handoff too. The builder updates the `App::run` rustdoc (`lib.rs:309-311`) to name the cap.
4. **Spec gap.** "The logging of `App::run` SHALL use it" has no scenario. Add one: when `serve` runs with `RUST_LOG=debug`, no `bollard` debug line is written. The unit test that design.md already plans covers it.
5. **Decision 5.** `registry` is already on, through tracing-subscriber's default features (`Cargo.toml:76` keeps the defaults). Drop the "add if lacking" clause.

## Questions for the owner

None.

## Not checked

- Whether hyper or hyper-util log bodies at `trace`. I read only bollard and bollard-stubs; bollard-stubs logs nothing.
- I built no prototype.
- `flow-step-replaying` touches only cicada-actors, so it does not clash with this change.
