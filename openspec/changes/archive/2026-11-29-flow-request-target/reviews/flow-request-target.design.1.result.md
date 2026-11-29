Verdict: not yet

## Blocking

1. A lost outcome can never be sent again (design.md decision 4; spec "replies its outcome in a turn of its own"). Only the armed `Continue` sends it, and an ended run ignores every other `Continue`. A retry or redrive gets a new id, so it is not armed. A purged, killed or refused outcome `Continue` leaves the caller waiting forever with no fix, unlike flow-ends, where a public `Continue` recovers a stalled run. Fix: on an ended run with a route not yet replied to, any `Continue` sends the outcome. Add the scenario.
2. A legal output can make the reply impossible (decision 3 with flow-ends decision 2). The output may be 61 levels deep. `FlowDone` adds one level, and `ReplyTo::encode` refuses anything over 61 for good. The flow caller is never told. Fix: check the output at depth 1 (at most 60); both ship together. Add the scenario.

## Notes

1. Impact names only `cicada-actors`. The sample service's `flows.onboarding.json` snapshot changes too. Add `cicada-sample-service`, the snapshot update and an E2E run.
2. A second `Start` with another route is ignored without a word, so that caller hangs. Better: the same route does nothing, another route is refused for good.
3. An actor route without a correlation id gets an arbitrary one, from the end turn. Have `Start` save its own correlation id into the route.
4. The "deleted caller" test cannot use a child target: deleting the caller deletes the run too. Name an actor caller or `Target::create`.
5. Docs handoff: add the flow paragraph of `docs/architecture.md`. Name the Rust type of `Start`'s field. List the break for exhaustive `FlowMsg` matches in the CHANGELOG.

## Owner

- Q1: Should a second caller of the same run be refused, or should every caller get the outcome? My pick: refuse it.

## Not checked

How the core classifies a commit to a missing recipient. Proposals after work-id-header.
