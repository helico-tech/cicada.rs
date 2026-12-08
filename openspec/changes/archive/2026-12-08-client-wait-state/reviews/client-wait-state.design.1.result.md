Verdict: not yet

## Blocking

1. Spec and design disagree on which transport errors are asked again, and that path has no scenario. Where:
   `specs/management-api/spec.md` ("on a transport error") vs `design.md` decision 3 ("not a request-building
   error"). Why: `ClientError::Http` holds reqwest builder errors; reqwest 0.13.5 gives one for a non-http(s) base URL
   (`url_bad_scheme`), so under the spec a wait on `ActorClient::new("htp://node")` never ends. Only `503` has a
   scenario and test. Fix: use the design's wording in the spec, add a transport error to the "does not answer"
   scenario, and test it with a broken first GET body, as `lose_first_ack` in `tests/client.rs` does.

## Notes

1. Decision 3 asks again on `503` only. The crate already calls `408/429/502/503/504` and transport "unavailable"
   (`turns.rs`, `actor_api.rs`). A proxy before a restarting node answers `502/504`; a wait only reads. Prefer that
   set. (The send rule stops after 3 attempts.)
2. Decision 6: a caller cannot "read the error"; skipped errors are dropped and `timeout` gives `Elapsed`. A wrong
   host waits until the timeout, as decision 2 rejects for a wrong address. Fix the sentence.
3. Docs: `|s: FlowState<I, O>| s.outcome(&run)` does not compile (`outcome` borrows the dropped state). The guide
   block is a doctest; the handoff should return the ended state, then call `outcome`.
4. Tests: `client.rs` runs in real time on real TCP with a live node; paused time jumps during I/O. Say real time
   with a short `every`; drop "if they do" (middleware tests exist); add a status that ends the wait (`500`).
5. Update `ClientError::Invalid`'s doc for a zero `every`.

## Questions for the owner

- Q1: Ask again on the crate's unavailable set? My pick: yes.
- Q2: Is "timed out" enough for Factory's `run` when the node never answers? My pick: yes.

## Not checked

Nothing built or run; E2E.
