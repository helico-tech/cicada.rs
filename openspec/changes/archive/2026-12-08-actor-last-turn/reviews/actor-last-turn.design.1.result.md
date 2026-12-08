Verdict: ready for tasks

## Blocking

None.

## Notes

1. The restart path on PostgreSQL. A delete and a create of one address in the same commit keeps the row. The UPDATE in `store/postgres/store.rs` (about line 2462) resets every column, so it must also set `last_turn_at = NULL`. The supervisor restarts a failed child this way, and that child always has a time. Test (3), "delete and create", can pass with a separate delete and create and miss this path. The tasks should name `control_a_restart_of_an_actor_that_is_there_starts_a_new_life_in_every_field` (x commits a turn there) and add `lastTurnAt` to `record()` in `tests/fuzz/compare.rs`.
2. Upgrade window. On PostgreSQL, a schema-9 node's restart in one commit keeps the old life's time. That contradicts "a new life starts with none" (ADR Decision, spec "A new life"). Name it in the ADR's Consequences and the migration-10 module docs, the way migration 7 says "leaves another writer's details in place". The additive claim rests on the existing `added_column` test; say so in Tests.
3. ADR Context says "every turn ends in a commit or in no write at all". This is not accurate: a release clears the lease, and the next claim adds to `lostClaims`. Reword it before the ADR is accepted.
4. Spec "Only a commit of the actor's turn changes the time": "a pause or resume" can be read two ways. An actor's own turn may pause, resume or purge itself (`CommitRequest.controls`), and that commit does set the time. Write "an operator's or another actor's pause, resume or purge".
5. Claim-limit commits count, although no handler runs (architecture glossary), while the Why says "last ran a turn". The rustdoc and the handoff should say this plainly.

## Questions for the owner

None.

## Not checked

No tests run. `openspec validate actor-last-turn --strict` passes. Did not check the exact OpenAPI output, or the PostgreSQL `get` and listing column lists line by line.
