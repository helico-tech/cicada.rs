# Bound the waits after a handler

## Decisions

1. Use the existing monotonic TTL budget for in-flight calls and backoff. Check it before
   every attempt, including the attempt following a sleep. Use checked deadline arithmetic.
   New reads and retries require a live lease with time left. A ready answer to a call already
   sent wins a tie with its timer, as for worker completion. Renewal can extend the confirmed
   lease, never the fixed budget. These limits cover cooperative async waits, not synchronous
   code or a stalled executor.

2. Node and Worker share one budget across the buffered creates (raw and typed) of a returned handler, fixed at
   entry to the checks from the latest confirmed TTL. Giving each create a fresh window lets
   many slow lookups hold the actor for many TTLs. Keep every lookup fresh. An exhausted
   read while the lease is live follows the existing nonretryable Node failure path with no
   effects, even with a message retry policy. Preserve the last store error on exhausted
   backoff. A pending read cut off by the timer gets a useful unavailable error. Keep existing
   lease-loss and cancellation handling. Raw lookups inside the handler remain in max_turn.

3. A local commit has a separate fixed TTL from commit start. Share it with the no-effects
   fallback after a definite refusal or rejection. Keep the existing local first-attempt
   eligibility and the store's epoch fence. A keeper failing mid-commit does not drop an
   already sent local call. Bound that call by the fixed budget. A lost guard stops further
   retries. The claim-limit path also uses this helper and must stay bounded without a keeper.
   Leave the separate worker completion rules and server-side single attempts unchanged
   (ADRs 0038, 0039). Do not combine the two retry loops behind a new public abstraction.

4. An unanswered commit may already have landed. On timeout, drop the wait and abandon this
   turn without release, replacement failure, acknowledgement to observers or further renewals.
   Wake dispatch for possible effects on every uncertain exit, including a previous unavailable
   attempt. Retain the same request on retry and the existing handling of acknowledged outcomes.
   Expiry and another claim remain possible after abandonment (architecture G6, S5 and S7).
   Treating cancellation as a rollback or spawning an unconstrained background commit would be
   unsafe. Preserve SQLite's writer settlement and PostgreSQL's commit and notification behavior.

5. Protect every PostgreSQL backend transaction before adding cancellation points. `Tx` exists
   before awaiting the raw BEGIN and records when a successful COMMIT or ROLLBACK ends it.
   Move the transaction macro's close-on-drop decision to `Tx::drop` so every exit with `open`
   set discards its connection, including cancellation during BEGIN, body or end. Pooling one
   in that state could let another borrower commit partial writes or inherit a read-only
   transaction. Keep clean connections reusable and notifications transactional.

6. Give SQLite backend writes an owned cleanup guard before awaiting BEGIN IMMEDIATE or the
   store clock. For every interrupted write that might hold the file lock, move the writer
   guard into settlement on the live runtime and queue rollback behind outstanding driver
   work even if no hints were collected. Do not rely on the same handle writing again. Reuse
   the existing settlement path. Publish exactly one resync only for uncertain COMMIT with
   hints, after settlement and before returning the writer. Keep known rollback silent,
   close waiting on the writer and rollback on next use if runtime shutdown interrupts cleanup.
   Reads use the existing pooled reader path in WAL mode. Leave store close and migrations alone.

## Verification and docs

Inject paused-time waits at the registry, commit and acknowledgement boundaries. Model a sent
operation continuing in the store even after the caller times out in the existing stale-commit
test. Keep that test's name and assertions on LeaseLost, state, effects and attempts. Verify
the real stores' existing cancellation tests. With one PostgreSQL pool slot cancel a transaction
after mutation before COMMIT, reuse the pool and independently verify rollback. With two SQLite
handles test early cancellation and each commit phase without first writing on the original handle. No schema, protocol, guarantee or public options
change. No existing doc block, link, guarantee row or skill route breaks. Hand off the budget
boundaries, uncertain outcomes and the tests relevant to G6 and S5 to the docs session.
