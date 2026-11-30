# Design

## Context

ADR 0089 (written with this change, Proposed) holds the rules W1–W12. The fixtures of ADR 0047 are four format-1 JSON
files in `fixtures/`, checked by `crates/cicada/tests/fixtures.rs` against the Rust implementation with no update
switch, and packed into the release archive by `scripts/package-fixtures.py`, which checks exact membership
(`FIXTURES`). This change adds no behaviour: the rules describe what the Rust worker already does.

## Decisions

1. **The rules live in ADR 0089**, the normative text; `fixtures/worker.json` lists them by id and title with their
   source ADRs, so a referee and a port can name them. A test checks the ids are `W1`..`W12` in order and each appears
   as `**W<n> ` in the ADR. Not taken: rule texts in the fixture too (two copies drift), or only in the docs (docs-owned
   prose, no machine-readable ids).
2. **One fixture file, `fixtures/worker.json`**, format 1: `rules`, `app`. Packed as the fifth member of the archive.
   Not taken: a separate archive (more release code), or a file per part.
3. **One actor type, `conformance.probe`.** Its contract (JSON text in a string, as `contracts.json` does):
   - state `{"pings": integer >= 0}`, required, no other properties;
   - `Ping {}`: `pings` + 1;
   - `Sleep {ms: integer 0..600000, probe: string}`: `POST <probe>/start`, sleep `ms`, `POST <probe>/end`, state
     unchanged. The referee gives a probe URL of its own; a stopped handler never posts `end` (W1);
   - `Fail {reason: string}`: the handler fails with `reason`, a handler error; whether it is retried follows the
     message's retry policy, which the sender sets (the referee sends without retries);
   - `Send {to: string, count: integer 1..10}`: sends `count` `Ping`s to the address `to`, state unchanged.

   `app.contract` holds the text, `app.hash` its hash, `app.messages` one sentence per message for authors. Reason:
   four messages reach every rule (`Sleep` for W1/W2/W3, `Send` for W4's send ids, `Fail` for failure reports, `Ping`
   for state); one type keeps a port small. Not taken: a type per behaviour (more contracts to port, nothing gained).
4. **Start-up steps for W12**, in `app.start`: create `conformance.probe/a` with `{"pings": 0}` and send it `Ping`.
   Optional: a worker without start-up code skips them, and the referee marks W12 not applicable. No watch: a watcher
   must declare `Failed` and `Stopped` with the exact cicada schemas (`watcher_problem`), which would add two messages
   to every port for one call that shares the classification of the other two.
5. **Checked like the other fixtures**: the test parses `app.contract` with the Rust contract type, checks its hash
   equals `app.hash` and that it registers as a valid type (`TypeDef` validation), checks the four message names
   against `app.messages`, and checks `rules`. No update switch (ADR 0047).
6. **Packaging**: `worker.json` joins the fixture list in three places that name it: `FIXTURES` in
   `scripts/package-fixtures.py`, `archives()` in `scripts/gate.py` (line 1141) and the fixture set of
   `scripts/test_gate_release.py`; `scripts/test_package_fixtures.py` checks the five members. The lists are fixed in
   the scripts, not read per tag: releases are made with the current driver at a new tag, and a release of 0.29.1 or
   later needs the file. An interrupted older release resumes with the driver of its pinned commit (ADR 0047).

## Version and compatibility

No public API, wire format or behaviour changes; one more fixture file and archive member. The next release notes it.

## Tests

- `crates/cicada/tests/fixtures.rs`: the new file's format, rule ids against ADR 0089, contract hash and validity,
  message names.
- `scripts/test_package_fixtures.py`: five members, and a missing `worker.json` refuses packaging;
  `scripts/test_gate_release.py`: its sandbox holds the five files.

## Docs

Handoff only, nothing blocks: a table of W1–W12 for the docs (in the style of `docs/guarantees.md`, each row naming
its referee case once the referee exists); the architecture's section on workers pointing to ADR 0089; "four" fixture
files becomes five in `docs/guide/http.md` and `docs/how-to/releasing.md`. The `conformance-fixtures` spec text gains
the fifth file.
