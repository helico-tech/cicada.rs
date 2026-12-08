# Docs handoff for member-probe-timeout

Version: 0.32.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

Built with `pool-ensure` and `scheduler-slot` (ADR 0083); the design and tasks are in `openspec/changes/pool-ensure/`.

## What changed

`cicada-actors` lets a placement member bound the wait for its probe (no message, contract or wire change; the member
is a task, not an actor):

- `MemberSettings::with_probe_timeout(self, timeout: Duration) -> Result<Self, InvalidPlacement>`: refuses zero, as
  `with_interval` does. `MemberSettings::probe_timeout(&self) -> Option<Duration>` reads it. The default is none: a
  member waits for its probe as before.
- With a timeout, a round runs the probe under `tokio::time::timeout`. A probe that has not answered in time is
  dropped, which cancels what it awaits, and counts as `None`: no offer that round, so the node goes silent at the pool
  by itself. The next round calls the probe again; one probe runs at a time and nothing is left in the background.
- The member logs one warning (with the pool and the timeout) at the first timeout after its start or after an answer,
  and one info line at the first probe that answers in time after that, whatever it returns. The flag is in memory: a
  restart forgets it, so the first timeout after a restart warns again.

Proved by, in `crates/cicada-actors/tests/placement_member.rs`: `a_zero_probe_timeout_is_refused`,
`a_probe_that_hangs_is_dropped_after_the_timeout_and_the_node_goes_silent` and
`without_a_timeout_a_slow_probe_is_waited_for_and_offers`; in `crates/cicada-actors/tests/placement_duplicate.rs`, the
binary that reads what the member logs: `probe_timeouts_are_logged_once_when_they_start_and_once_when_the_probe_answers_again`;
and the doctest of `MemberSettings` (`crates/cicada-actors/src/placement/member.rs`).

## 1. The member, a probe that hangs

**Where.** `docs/guide/actors.md`, `Placement pool`, `The member` part: the last bullet ("The member cannot read the
pool's silence: keep the interval below it. Bound a probe that may hang with a timeout of your own, as it holds back
the rounds.") and the paragraph before the bullets ("A round runs at the start of `run` and then every interval …").

**Text.** Replace "Bound a probe that may hang with a timeout of your own" with: set
`MemberSettings::with_probe_timeout(timeout)` (from 0.32.0; zero is refused) for a probe that may hang, and keep it
below the interval. A probe that has not answered in time is dropped and the round sends no offer, so a runtime that
hangs makes the node go silent at the pool, as one that does not answer; the next round asks again. The member logs
one warning when probes start to time out and one info line when one answers in time again. Without a timeout, the
default, the member waits for its probe as long as it takes and the rounds wait with it.

**Caveats.** The timeout drops the probe's future, which stops only what it awaits: a probe that blocks its thread
without awaiting (a synchronous call) cannot be stopped, so a probe must await its runtime (or move blocking work to
`spawn_blocking`, which then runs on). A timed-out round offers nothing, not the last answer.

## Blocking

None. No doctest, link, guarantee row or skill route changes: the change only adds API.

## Status

Finishing checks of the batch (`openspec/changes/pool-ensure/tasks.md`, task 6): `cargo fmt --all --check` and
`cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo test -p cicada-actors --all-features` 961 passed;
`cargo test -p cicada-examples --doc` 67, `--test docs` 11, `--test skill` 18 passed; `cargo test --workspace` with
PostgreSQL 4,289 passed, 0 failed; `openspec validate --strict` valid. All text above is proposed; no protected prose
was written.
