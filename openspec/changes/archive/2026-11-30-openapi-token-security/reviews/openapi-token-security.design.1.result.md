Verdict: not yet

## Blocking

1. **403 cannot happen on a worker route.** design.md Decision 3 and the spec scenario "A client generated from the document knows the token" (`POST /leases` describes 401 and 403). In `crates/cicada-app/src/tokens.rs` `check`, a route that needs `worker` lets any known token through: worker or operator. So a worker route only ever answers 401. The document would describe an answer the server never gives, and the spec would require it. Fix: 401 on every operation that needs a token, 403 only on `operator` operations. Change the scenario to match, and add one for an operator route such as `DELETE /actors/{type}/{key}`, with 401 and 403.

2. **The `ALL` test cannot do what it claims.** Decision 4 and Tests: "a unit test that compares it with the constants of the module (a match over each)". Rust cannot list a module's constants, so a match over the known names never catches a new constant that someone forgot to add to `ALL`. That gap is exactly what the Why is about ("listed nowhere as a whole"). Pick a way now. My pick: define the constants and `ALL` from one `macro_rules!` list, so the two cannot drift and need no test. The other way: a test that reads `api/mod.rs` and compares its `pub const` names with `ALL`.

## Notes

- Tests: `OPEN_ROUTES` also holds `HEAD /health`, which is not an operation of the document. The read router's document has only part of `WORKER_ROUTES`. Say "the `GET` entries of `OPEN_ROUTES`" and "the `WORKER_ROUTES` that the document has".
- `security: [{"bearer": ["worker"]}]` reads as "needs the worker scope". Say in the scheme's description that an operator token reaches every route.
- Only the document uses `scope_of`. The check keeps its own suffix match, so two match functions read the shared lists. That is fine, but the name clashes with `Tokens::scope_of` in `tokens.rs`. Consider `route_scope`.
- Say where `Problem.type` gets its `examples`: in the `secure` pass (my pick, so `cicada::api::Problem` stays unchanged) or through a schemars attribute in `cicada`.

## Questions for the owner

None.

## Not checked

I did not check whether aide accepts a pass over the document after `finish_api`, or the proposals after `worker-protocol-rules` (I found no clash with that one). I ran no build or tests.
