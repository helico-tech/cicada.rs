Verdict: not yet

## Blocking

B1. Spec contradicts design (`specs/projections/spec.md`). "Start refusals" refuses "a filter name with a capital"; decision 1 and `projection-store` decision 7 (and its built `check_filter`) allow `endedAt`. Use a filter name with `-`. The TestActors requirement says "until a scan finds nothing to do", yet a scan still finds an actor in back-off: use the design's "writes no rows and completes nothing".

B2. Idle hints are not deduplicated (decision 2, "While idle it takes them as they come"). Each hint costs one `rows` call, one at a time. In "A busy actor" (1 commit/s, 3 s calls) the queue grows, and other actors' hints wait behind copies of one address until the 60-s scan or a hub lag. One rule everywhere: take the hints received, each address once. Add a scenario: a busy actor does not delay another's hint.

## Notes

1. Dropping a type from `sources`, or changing `FILTERS`, without raising `VERSION` keeps stale rows for good. Say so in the rustdoc.
2. No scenarios for `Gone` during a call, a `Corrupt` actor, `stop` aborting `rows`, or the status's states. Name the `RowsError` for a repeated filter, bad limit or bad cursor.
3. Decision 2: `Stale` from a new life does not mean a newer result was written; fix the sentence.
4. Size: about 6 tasks. If over 5, move decision 6 to `projection-api`.
5. Handoff: `projection` in AGENTS.md's map; "send-only" in `ActorSystem`'s rustdoc; "only serves HTTP" for `--types none`.

## Questions

Q1. Every node with a store runs `rows`, `worker --store` too. Factory's rows read files: can every node reach them? If not, the others fail those actors forever. My pick: document that `rows` reads only what every node reaches.

## Not checked

No build or tests; PostgreSQL paths; earlier reports.
