Verdict: ready for tasks

## Blocking findings

None. The code matches what the design says: `serve` binds before `routes` (node.rs 314–323), `local_addr` is read later and its failure path calls `stop_all`; moving it up to just after the bind is safe and simpler. `HttpFn` and `routes` have one call site each. The unit test near node.rs 1418 also calls `routes`, so it has to change with it. No later change is in the order.

## Notes

1. **`token_check` goes beyond the Why.** Factory's rule only needs `listen`. A host could read `token_check: true` as "my merged routes are protected". `#[non_exhaustive]` lets the field come later without a break. I would drop it. If it stays, its rustdoc must say that merged routes are never checked (design decision 4 says this only about "the host's own layers").
2. **`Copy` limits future fields** (design decision 2). If a later field is not `Copy` (a path, a list), removing the derive breaks hosts. That conflicts with "a field can be added later without a break". Derive `Debug` and `Clone` only, or accept the limit on purpose.
3. **The spec's order rule is in two places.** `openspec/specs/app/spec.md` "The host can change the HTTP side" states the call order for `App::http` alone. The ADDED requirement states it for both methods. That is fine, but a MODIFIED requirement would keep one source of truth.
4. **The rustdoc of `App::http` should point to `http_with`.** It should also carry the ADR 0087 caveat, so a host finds the context from the method it already uses.
5. **The handoff should name the edge cases:** `0.0.0.0`, `::` and IPv4-mapped `::ffff:127.0.0.1` read as not loopback. A container that publishes a port therefore gets no host routes (the safe default).

## Questions for the owner

- Q1: `#[non_exhaustive]` means a host cannot build an `HttpContext` in its own unit tests. It can test its closure only by running `serve`. Is that acceptable for Factory? My pick: yes, keep it.

## Not checked

I did not build or run anything. I did not read ADR 0087 or 0086 in full, only the spec and the guide text about them. I did not look at Factory's code.
