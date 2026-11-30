Verdict: not yet

## Blocking

1. **The worker scope is claimed narrower than it is.** ADR 0087 says a worker token "cannot read, delete, cancel or purge". But `POST /leases` leases any registered type, using the hash from `GET /types` (system.rs:895-921). Each lease returns state and message. `/leases/complete` commits any state and any sends. Create and send reach every type. With the container actor hosted, that means any image and bind mounts, so code runs on the Docker host. ADR 0040 already grants workers "trusted write authority". Fix: say plainly in the ADR and the design that a worker token reads and writes every type's actors and sends to any actor. Owner: A.

## Notes

1. Decision 5: say that a request with no `MatchedPath` (the fallback) needs `operator`. Test the suffix rule with a prefix too: under `/actors/{type}/{key}`, `GET /messages` matches a worker template, and only the method keeps it out.
2. Decision 6: two `Authorization` headers should get 401, not "the first wins". Say whether upper-case hex is accepted. The 401 detail and logs must never contain the header.
3. "The file holds no secret" is true only for random tokens. Unsalted SHA-256 of a weak token can be cracked offline. Drop the sentence, or refuse presented tokens under 32 characters.
4. Docs: the list misses `skills/cicada/SKILL.md:85` ("no authentication of its own") and the `--listen` help text. "No public Rust API changes" does not hold: Decision 6 adds public `problem_types` constants.

## Questions for the owner

A. For Factory's VMs outside Azure, is "worker token = all the data, no admin routes" enough? My pick: yes, stated honestly. Limits per type would be a separate change.

## Not checked

Nothing was built or run. I did not check that `MatchedPath` keeps a nest prefix under `fallback_service`. Not read: architecture.md:537.
