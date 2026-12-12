Verdict: not yet

## Blocking

B1. The problem types are not named (design.md decision 3, specs/projections-http). The client maps answers by problem type: `ActorClient::remove_type` takes 404 only as `no-such-type`, 409 only as `type-in-use`. Without named types, a 404 `not-found` from a server without the route reads as `NotFound`. They are permanent constants in `problem_types::ALL` and OpenAPI, and type-registry's spec names its types. Fix: name both (e.g. `404 no-such-projection`, `409 projection-declared`) in the decision and the spec. projection-api's 404 names none either: one line in its proposal.

## Notes

1. specs/projections says a removal waits for a completion only. Writers take the name lock too, and decision 2 expects other nodes to write. Add a scenario: a write that waited creates the version again, not complete, with only its actor's rows; no row stays without its `projections` row.
2. A bad name: `Store` refuses it as `StoreError::Invalid`, which `problem.rs` renders as 400. Say whether the core answers `NotFound` or the handler maps it. Also: one result type or two, and which module. `Absent` matches `RemoveTypeResult`.
3. An actor's delete (source lock) and a removal (name lock) share no lock but delete the same rows. They can deadlock, as projection-store's completion can, and the store's re-run covers it. Say so.
4. The late completion (`complete: true`, rows missing) is in no scenario and not in ADR 0102's "Not promised", which can still change. "Removed while another node declares it" tests the runner but sits under a store requirement.
5. Handoff: also the "Control" row of `docs/guide/app.md`.

## Questions for the owner

None.

## Not checked

The projection code is not built: claims checked against the earlier designs only. Not checked: whether the CLI's 30 s timeout drops the handler and rolls back a large removal. `openspec validate --strict` passes.
