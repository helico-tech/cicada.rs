# D01 — The turn log is on by default

Source: developer-experience review, 2026-12-24: a newcomer's node failed three ways (a state that no longer decoded,
a flow whose replay did not match, Docker not reachable) and the server's log stayed empty each time.

## Problem

`TurnLog` (`crates/cicada/src/observer.rs:346`, log target `cicada::turns` at `:310`) logs turns and their failures,
and its doc says: "Add it with `.observe(TurnLog)`; it is not on by default." `App` installs only what the host
passes to `App::observe` (`crates/cicada-app/src/lib.rs:204`); nothing in `crates/cicada-app` names `TurnLog`. A
developer who has not read that line sees nothing when a handler fails.

## Change

1. `App` installs `TurnLog` for `serve` and `worker` unless the host turns it off: `App::quiet_turns()`, and the
   setting `--turn-log off` with `CICADA_TURN_LOG`.
2. At the default log level a failed turn is one line: the actor, the message type, the message id, whether it will
   be tried again, and the reason. A turn that ended well is logged at a lower level, so a busy node is not noisy.
   Change `TurnLog`'s levels if they do not give that.
3. Check the three cases of the review and make each give a line: a stored state that does not decode into the
   type's state, a flow whose replay does not match its journal, and a container job whose runtime cannot be reached.

## Done when

- [ ] A test of `App`: a hosted actor's handler fails; the captured log at the default level holds one line with the
      actor's address, the message type and the reason.
- [ ] A test: a turn that ends well adds no line at the default level.
- [ ] A test: with `--turn-log off`, or `App::quiet_turns()`, neither is logged.
- [ ] The three cases above each give a line; name the tests in your report.
- [ ] `docs/guide/app.md` and `docs/operations.md` say that the log is on, what a line holds and how to turn it off.
      `docs/reference/cli.md` is regenerated.

## Check

```sh
cargo test -p cicada-app --all-features
cargo test -p cicada --all-features observer
```

## Out of scope

Metrics and traces: `cicada-otel` has them.
