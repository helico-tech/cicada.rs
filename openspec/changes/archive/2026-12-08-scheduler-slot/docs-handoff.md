# Docs handoff for scheduler-slot

Version: 0.32.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

Built with `pool-ensure` and `member-probe-timeout` (ADR 0083); the design and tasks are in
`openspec/changes/pool-ensure/`.

## What changed

`cicada-actors` exports the header name and a reader for it (no message, contract or wire change; the header itself is
as before):

- `pub const SLOT_HEADER: &str = "cicada-slot"` in `scheduler`, re-exported at the crate root next to `Scheduler`.
- `Scheduler::slot(message: &cicada::store::Message) -> Option<Timestamp>`, an associated function. In a turn:
  `Scheduler::slot(turn.message())`. It gives the slot a message carries in the header, and `None` when the header is
  absent or not exactly in the form the scheduler writes: UTC to the second, as `2026-11-13T02:00:00Z`. So `None` for
  a `Run` sent without a slot, and for `tomorrow`, an offset (`+00:00`), a fraction (`.5Z`), an unpadded form
  (`2026-11-13T2:0:0Z`) or a leap second (`23:59:60Z`).

Proved by `a_target_reads_the_slot_of_a_delivery_and_none_for_a_run_now` in `crates/cicada-actors/tests/scheduler.rs`,
the unit tests `the_written_form_reads_back` and `another_form_gives_none` in `crates/cicada-actors/src/scheduler.rs`,
and the doctest of `Scheduler::slot`.

## 1. Scheduler, the slot of a delivery

**Where.** `docs/guide/actors.md`, `Scheduler`, the paragraph after the diagram ("Here the configured target message
is `WorkerMsg::Note` … Scheduled deliveries carry `cicada-slot` in UTC to the second; a manual `Run` has no slot.").

**Text.** A target reads the slot with `Scheduler::slot(turn.message())` (from 0.32.0), which gives the slot of a
scheduled delivery and `None` for a manual `Run` or a header in any other form; `SLOT_HEADER` names the header for
code that reads it by hand. Key work by the slot, so a delivery that runs twice does the work once.

**Caveats.** It is "the slot a message carries": it reads only the header, not the sender, so a relay or a test may
set it. A node whose `CopyHeaders` names `cicada-slot` carries it onward to the messages the target sends, where
`Scheduler::slot` then gives `Some` too. It accepts only the exact form the scheduler writes, so a receiver that keys
by the raw header and one that keys by the parsed slot agree.

## Blocking

None. No doctest, link, guarantee row or skill route changes: the change only adds API.

## Status

Finishing checks of the batch (`openspec/changes/pool-ensure/tasks.md`, task 6): `cargo fmt --all --check` and
`cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo test -p cicada-actors --all-features` 961 passed;
`cargo test -p cicada-examples --doc` 67, `--test docs` 11, `--test skill` 18 passed; `cargo test --workspace` with
PostgreSQL 4,289 passed, 0 failed; `openspec validate --strict` valid. All text above is proposed; no protected prose
was written.
