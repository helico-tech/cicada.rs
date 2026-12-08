Verdict: not yet

## Blocking

1. The spec delta contradicts itself (`specs/flows/spec.md`, "A cleanup gives back what the main code took", first
   and last sentences). "Nothing with no main request `id`" covers a main entry `id` that is a step, which the new last
   sentence says fails for good; `pools.rs` 255-274 returns `Ok` only with no main entry `id` at all. Rewrite the first
   sentence, no design change: "nothing with no main entry `id`; a main entry `id` that is no request to a permit or
   placement pool SHALL fail the turn for good, with or without a main `{id}:release`; for a pool request, nothing with
   a main `{id}:release`, and `Release` with the answer's ID after a main `granted`."

## Notes

1. Decision 4 lists four long doc lines; there are ten prose ones. Also `actor/mod.rs` 158, 439, 1054 (121),
   `actor/wire.rs` 67 (122), `archive/mod.rs` 77 (122), `fake.rs` 322 (121). List them, or say "every prose doc line
   over 120". `outputs/memory.rs` 20 is doctest code: leave it.
2. Only misuse with a release gets a test; misuse without one (main step `permit`, no release) is untested too. Make the
   new test a two-row loop, as `cancel_flow_of_a_run_that_is_no_child_or_of_a_long_id_fails_for_good` is.
3. Upgrade: a cleanup in progress that replays such a misused `give_back` now fails for good and stays `cancelling`.
   The `Fixed` line should say so and give the recovery: fix the cleanup, send a public `Continue`.
4. Simpler set-up than a new `Plan` field: create the `taker` run with given progress (as `answered_as` does) and
   send `Cancel` without a `Continue`; the main code never replays.

## Questions for the owner

None.

## Not checked

No build or test run. Decision 1's line numbers checked only for the container actor. `openspec validate
give-back-check --strict` passed. The crates meet `actor-last-turn`'s nowhere.
