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

- [x] A Rust test runs every case and passes; the cases cover the list above. Name the count in your report.
- [x] Breaking a rule on purpose (for example, calling a finished step again on replay) fails at least one case.
      Say in the report which rule you broke and which case caught it, then undo it.
- [x] `python3 scripts/package-fixtures.py` packs the new cases, and its tests pass.
- [x] `fixtures/README.md`, or the doc that describes the fixtures, describes the form so that a port in another
      language can run them.

## Check

```sh
cargo test -p cicada-actors --all-features
cargo test -p cicada --test fixtures
python3 -m unittest discover -s scripts -p 'test_package_fixtures.py'
```

## Out of scope

The TypeScript engine: T06.

## Design

One new file, `fixtures/flows.json`, format 1, with 387 cases. A case is one turn: what a worker leases goes in,
what it reports comes out. The Rust test hosts a `FlowActor` in a real `Worker` on a fake `TurnSource` that hands out
that one turn and keeps its report. So the engine and the runtime around it are the real ones, and no hook is added.

A case as a port reads it:

```json
{ "name": "replay-calls-only-the-new-step", "rule": "replay",
  "flow": { "run": [{ "run": "account" }, { "run": "mail" }, { "return": { "id": { "$": "account" } } }] },
  "now": "2027-01-01T00:00:00Z",
  "state": { "input": null, "armed": "m1", "journal": [{ "kind": "step", "id": "account", "result": "a1" }] },
  "message": { "id": "m1", "type": "Continue", "retry": "default" },
  "calls": [{ "key": "flows.case/r1/mail", "returns": true }],
  "expect": {
    "state": { "input": null, "status": "running", "armed": "new:1", "replies": [], "cleanup": [], "journal": [
      { "kind": "step", "id": "account", "result": "a1" },
      { "kind": "step", "id": "mail", "result": true, "at": "2027-01-01T00:00:00Z" }] },
    "sends": [{ "id": "new:1", "to": "flows.case/r1", "type": "Continue", "retry": "default" }] } }
```

- **Top level**: `format`, `about`, `run` (the address of the run in every case), `defaultRetry` (what `"default"`
  stands for), `rules` (id and title, as in `worker.json`; each has a case, each case names one) and `cases`.
- **`flow`**: `run` and `onCancel`, each a list of steps, and the settings `retry` and `keep`. A step is an object
  named by its first member: `run`, `all` (`count` calls), `sleep`, `send`, `request`, `requestFlow`, `wait` (`for`,
  `mode`, `timeout`), `signal`, `fail`, `return`; in a cleanup also `mainResult`, `mainReply` and `cancelFlow`. `catch`
  on a step holds the steps to do when it fails; without it the error is passed on. `as` names the type asked for.
- **Values** in a program may hold `{"$": "<step id>"}`, the result of that step, and `$input`, `$failure`,
  `$mayHaveRun` and `$mainKey`. There are no other expressions: a branch is a `catch`.
- **`message`**: the message of the lease, with `from`, `payload`, `correlationId`, `retry`, `attempt` and `failures`
  where they matter. **`now`** is the claim time.
- **`calls`**: exactly the calls the turn makes, in order, each with its idempotency key and what it `returns` or how it
  `fails`; `takes` lets time pass. A call that is not listed, or a listed one that is not made, fails the case.
- **`expect`**: `state`, the whole new state (absent: unchanged), `sends`, `creates` and `cancels` in the form of a
  lease report (absent: none), `stop`, or `fails` with `reason` and `retryable` in place of all of them.
- **New ids** are random, so the test writes the ids of the turn's sends as `new:1`, `new:2` and so on, in the order of
  the sends, wherever they appear. `{"$starts": "text"}` in an expectation matches a text by its start, only where a
  language's own decoder writes the rest. `{"$repeat": 1000, "of": …}` in a list and `{"$chars": 1001}` keep the cases
  of the caps short.
- JSON values are JSON here, not text: the cases hold no number that a parser can change.

The rules: `start`, `replay`, `mismatch`, `retry`, `may-have-run`, `caught-error`, `step-policy`, `parallel`, `sleep`,
`send`, `request`, `reply` (late, repeated, foreign), `wait`, `wait-timeout`, `join`, `signal`, `cancel`, `cleanup`,
`on-cancel`, `end`, `run-retry`, `child`, `outcome`, `keep` and `caps`.

**Docs.** `docs/flow-cases.md` has the form and how a port runs a case. The table of fixtures in `docs/guide/http.md`
links it. ADR 0108 decided the cases: its line `fixtures/flows/` becomes `fixtures/flows.json`, with what the file is
and what it leaves out. ADR 0047 names it. There is no ADR of its own.

**What breaks for users**: nothing. The release archive has a sixth file. No code of the engine changes.

**Not in the cases**, and said in the doc: the pools (`take_permit`, `take_place`, `release`, `give_back` and a grant
that comes back), as T07 brings them to TypeScript; a panic and a dropped future, as each language has its own; the
check that a target's type is registered, as only the node of a TypeScript worker does it; `replaying` and log lines;
`both`, which saves what an `all` of two calls saves; anything a decoder refuses before the turn.

**Not taken**

- A folder `fixtures/flows/`, as ADR 0108 says: the packager, its tests and every port read a flat set of files, and one
  file of cases is no harder to review.
- Cases of several turns: a turn is the unit both engines share, and a failure then names one rule. Whole runs stay in
  the tests of each engine.
- A test-only entry into the engine in place of a worker: it would leave out what the runtime adds to a turn.
- Only the changed members of the state in `expect`: shorter, but a port would need rules to merge them, and a member
  that must not change would not be checked.
- The message ids given by the case: a flow has no way to choose them, and adding one only for tests changes the API.
