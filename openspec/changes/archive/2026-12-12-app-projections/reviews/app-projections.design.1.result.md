Verdict: not yet

## Blocking

B1. Read before the first write (decision 5). With nothing complete it reads `P::VERSION`, but `projection-store` decision 6 answers `Superseded` for a version not yet in `projections`. A read after a fresh start fails after 3 tries, unnamed. Fix: an unlisted version gives an empty page, `complete: false`; name the error; add a scenario.

B2. Start check (decision 1). `ActorSystemBuilder::build` returns no `Result`, and `TestActors` registers after `initialize`. "Neither hosts nor registers" breaks valid setups either way: `serve --types none` with HTTP workers, a `--types` subset, an empty registry. Fix: the core checks name syntax only; `App::project` checks sources against every `App::host` type.

B3. Completion (decision 2). Does a scan that did work "find nothing behind"? If not, steady commits can keep a new version from completing. My pick: a scan through all its pages with no failure and no `Stale` completes it.

B4. A key used twice in one actor's `Rows` breaks the primary key. PostgreSQL and SQLite map that to `Unavailable`, the runner's error (decision 4), so one actor stalls the projection. Fix: refuse it as that actor's error. Classify `Corrupt` too.

B5. `rows` gets an `ActorSnapshot`, but `paused` and `last_turn_at` change without a new version, so no scan repairs them. Fix: a narrower type, or limit "nothing is missed".

## Notes

- Declare `rows` as `-> impl Future + Send`, like `Actor::handle`.
- `pool_warning` ignores the projections' connections.
- Say what `.after(cursor)` does after `Superseded`.
- `projection-api` shows `ROWS`; nothing here counts rows.
- Proposal: key "unique within the projection" contradicts "per source actor".

## Questions

Q1. After a rollback below a complete version, rows stay stale until `VERSION` is raised. Accept and document? Pick: yes.

## Not checked

Nothing built or run; `openspec validate --strict` passes. `advance_time_by` with back-off not traced.
