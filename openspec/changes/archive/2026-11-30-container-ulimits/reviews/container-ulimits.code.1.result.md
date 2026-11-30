Verdict: pass

## Blocking findings

None.

## Checked

- Tasks 1-5 ticked; each has its work in 0aff3505..70660bb1.
- Spec scenarios: "A spec without ulimits" (spec.rs default test, map.rs `None` assert), "No core dumps accepted"
  (fake.rs valid create, E2E), "An unknown ulimit" and "Soft above hard" (spec.rs, fake.rs, E2E with `Missing`
  status), "No core dumps" and "A limit the host does not allow" (E2E step). Every scenario has a test.
- Design: map of `Ulimit { soft, hard }` (`#[non_exhaustive]`, `new`), the 15 go-units names (list matches
  go-units), -1 as unlimited in the soft/hard comparison, check before `docker()` lookup in `create_unscrubbed` and
  before anything in the fake, `None` for an empty map, name order from `BTreeMap`, `Debug` field. No behaviour
  beyond the design.
- AGENTS.md rules: doc comments on `Ulimit`, its fields and `new`; CHANGELOG Added under `0.29.2 — unreleased`;
  0.29.2 in Cargo.toml, Cargo.lock, both skills, plugin.json; openapi.json regenerated (version line only). README
  pins stay at v0.29.1 as release-time edits. No schema, contract, CLI or guarantee change.
- Docs: no protected prose edited; docs-handoff.md matches the code (error message text, refusal rules, fake
  behaviour, start failure kind `Other`), Blocking "None" and Status "proposed, none written" are true.

## Notes

1. spec.rs `check_ulimits`: the `unlimited` closure is rebuilt per loop pass; it could sit above the loop or be a
   small fn. Style only.
2. Docker's `nice` and `rtprio` take small ranges (0..40, 0..99); the check accepts any value >= -1 for them, so an
   out-of-range value still fails only at start. The design's caveat on host limits covers this in spirit; the
   docs session may mention it.

## Not checked

- Did not run any test, clippy, fmt or the E2E class; relied on the builder's report (no gate evidence for this
  head, as ADR 0083 intends for builders).
- Did not verify the feature-alone builds (`docker` or `testing` only) myself.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28
