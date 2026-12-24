# F09 — The rules of the flow engine as shared cases

Source: the TypeScript plan (ADR 0108, decision 2). This task needs a design first. It comes after F03 to F07.

## Problem

A second flow engine will be written in TypeScript (T06). Without a shared statement of what one turn of a flow
does, the two drift apart on the first change. One turn of a flow is a function: the state, the message and the
results of the calls it makes go in; the new state and the effects come out. That can be written down as data.

## Change

1. Cases as JSON in `fixtures/` (ADR 0047). Each case holds: a flow as a small program in data (a list of steps:
   run, sleep, send, request, wait, signal, parallel calls, child flow, and what the flow returns), the state before,
   the message, the scripted result of each call, and the time. It expects: the state after, the effects (messages
   sent, timers armed and cancelled, actors created, the stop) and the outcome of the turn.
2. A test flow in Rust that interprets such a program with the real `Step`, and a test that runs every case through
   the real engine. No update variable: a case changes by hand and by review, as the other fixtures do.
3. Cases for every rule of the engine: a first turn; a replay; a step that fails and is tried again; a caught error
   (F03); a sleep; a request and its reply; a late and a repeated reply; a wait with a timeout; a signal before and
   after its wait (F04); parallel calls with one unfinished (F05); a step with its own policy (F06); a cancel in
   each phase and the cleanup; a failed run and its retry (F07); a child and its parent; the outcome sent to the
   one who started the run; the caps.
4. The fixture archive: `scripts/package-fixtures.py` packs five named files today and refuses any other. Add the
   new file or files to it, to its tests (`scripts/test_package_fixtures.py`) and to `crates/cicada/tests/fixtures.rs`
   where that test checks the set.

The design decides the form of a program and of a case, and whether the cases are one file or a folder.

## Done when

- [ ] A Rust test runs every case and passes; the cases cover the list above. Name the count in your report.
- [ ] Breaking a rule on purpose (for example, calling a finished step again on replay) fails at least one case.
      Say in the report which rule you broke and which case caught it, then undo it.
- [ ] `python3 scripts/package-fixtures.py` packs the new cases, and its tests pass.
- [ ] `fixtures/README.md`, or the doc that describes the fixtures, describes the form so that a port in another
      language can run them.

## Check

```sh
cargo test -p cicada-actors --all-features
cargo test -p cicada --test fixtures
python3 -m unittest discover -s scripts -p 'test_package_fixtures.py'
```

## Out of scope

The TypeScript engine: T06.
