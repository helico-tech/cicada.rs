# Docs handoff for worker-protocol-rules

Version: 0.29.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- ADR 0089 (Proposed, `docs/adr/0089-rules-for-a-worker-over-http.md`) numbers the duties of a worker over HTTP as
  rules W1–W12, with `cicada worker --server` as the reference: W1 Deadline, W2 Renewal, W3 Release, W4 One report,
  W5 Rejected, W6 Abandon, W7 Transport, W8 Decoding, W9 Identity, W10 Batch check, W11 Token, W12 Actor API. It
  defines the *deadline* of a lease: the worker's monotonic time when it sent the request that granted or renewed it,
  plus the granted TTL, less `min(TTL / 10, 1 s)`. No behaviour, guarantee or wire format changes.
- A fifth fixture, `fixtures/worker.json` (format 1): `rules`, each with `id`, `title` and `sources` (ADR numbers);
  `app`, the *conformance app*: one actor type `conformance.probe`, its contract as JSON text (`contract`), its hash
  (`hash`, `sha256:789d9fd7…`), one sentence per message (`messages`) and optional start-up steps (`start`, for W12):
  - state `{"pings": n}`, `n` an integer ≥ 0, nothing else;
  - `Ping {}` adds 1 to `pings`;
  - `Sleep {ms, probe}` POSTs `<probe>/start`, sleeps `ms` (0–600000), POSTs `<probe>/end`; a handler stopped before
    the end never posts `/end` (W1);
  - `Fail {reason}` fails the handler; a retry follows the sender's retry policy;
  - `Send {to, count}` sends `count` (1–10) `Ping`s to the address `to`;
  - start-up: create `conformance.probe/a` with `{"pings":0}`, then send it `Ping`. A worker without start-up code
    skips them, and the referee marks W12 not applicable.
- The release's `cicada-fixtures-vX.Y.Z.tar.gz` holds five fixture files and `SOURCE.json` from 0.29.1 on.
- Proved by `crates/cicada/tests/fixtures.rs`: `the_worker_rules_are_the_rules_of_adr_0089_in_order`,
  `the_conformance_app_has_its_hash_registers_and_documents_each_message` and
  `the_fixtures_are_five_format_1_files_with_unique_names_and_resolving_references` (renamed from `…_four_…`; no doc
  names it); `scripts/test_package_fixtures.py` (five members, a missing `worker.json` refused).

## 1. The table of worker rules

**Where.** A new page beside `docs/guarantees.md`, or a section of `docs/guide/http.md` after `Run a worker over HTTP`;
the owner picks. Link it from `docs/README.md`.
**Text.** In the style of `docs/guarantees.md`: one row per rule, `| # | Rule | Source | Referee case |`, the rule in
one line from ADR 0089 (`W1 Deadline` … `W12 Actor API`), its source ADRs from `fixtures/worker.json`, and the
referee case column empty until `conformance-referee` lands. An intro of two sentences: a worker over HTTP in any
language conforms when it keeps these rules, `cicada worker --server` is the reference, and ADR 0089 has the full text
and the definition of the deadline.
**Caveats.** The ADR is Proposed; the rules describe what the Rust worker already does. Nothing checks a worker
against them yet: the referee is a later change.

## 2. The architecture's section on workers

**Where.** `docs/architecture.md`, `Workers`.
**Text.** One sentence: the duties of a worker over HTTP that only the worker can keep are numbered W1–W12 in ADR 0089
(link), and `fixtures/worker.json` lists them for ports.
**Caveats.** None.

## 3. Five fixture files

**Where.** `docs/guide/http.md`, the paragraph "The four files declare `format: 1`" and its table; and
`docs/how-to/releasing.md`, "with the four fixed files".
**Text.** "four" becomes "five". A row for the table:
`| [worker.json](../../fixtures/worker.json) | The rules W1–W12 of a worker over HTTP (ADR 0089) and the conformance app: the contract and hash of conformance.probe, what each message does, and the start-up steps |`.
One sentence after the table: to run the referee against a worker, implement `conformance.probe` as `app` describes,
register and lease it with `app.hash`, and optionally run `app.start` as start-up code.
**Caveats.** Archives before 0.29.1 hold four files.

## Blocking

None.

## Status

Proposed text only; no protected prose is written. The `conformance-fixtures` spec delta in the change adds the fifth
file. Checks run: `cargo test -p cicada --all-features` with PostgreSQL (1936 passed, 0 failed), the fixture tests (9
passed), the script tests (133 passed), `cargo test -p cicada-examples --test docs` (11 passed), fmt, clippy and
`openspec validate --strict`.
