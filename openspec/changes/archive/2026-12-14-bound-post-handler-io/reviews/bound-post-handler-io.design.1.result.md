Verdict: not yet

Blocking findings

1. Design §4 and Verification overlook PostgreSQL cancellation before COMMIT. In `store/postgres/store.rs`, `transaction!` calls `close_on_drop` only after awaiting `end`. Dropping a pending registry read or commit bypasses that code. `Tx` uses raw BEGIN and has no Drop cleanup. SQLx 0.9.1 can ping and pool the connection with its transaction open. A later borrower could commit partial effects (G2/S2) or inherit a read-only transaction. Require discarding connections whenever an open Tx drops, including during BEGIN. Test cancellation after a write before COMMIT with pool size one, subsequent reuse and independent verification of rollback. The existing slow-COMMIT test covers a different phase.

2. The turn-leases scenario “A write remains pending” requires peer recovery. In `store/sqlite/store.rs`, cancelling after BEGIN IMMEDIATE but before COMMIT can leave the file locked indefinitely when a manual node goes idle. `WriteTx::drop` settles only Committing with hints. Even `write()` awaits BEGIN and store time before constructing that guard. The two-handle test in `tests/runtime/remote_completion.rs` masks this by first writing through the cancelled handle. Require rollback settlement from pending BEGIN onward, preserving existing resync rules. Test peer recovery after expiry without further activity on the first handle.

Notes

- Decision 2 should say all buffered creates. `turn.rs` sends raw and typed creates through `push_create`, so both receive post-handler checks.
- Consider landing store cancellation safety first if combined work exceeds five tasks.

Owner questions

None.

Unchecked

No runtime tests run. This was source review. Strict OpenSpec validation passed.
