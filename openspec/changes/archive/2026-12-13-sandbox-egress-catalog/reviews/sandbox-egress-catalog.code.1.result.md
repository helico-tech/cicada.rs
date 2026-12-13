Verdict: pass

## Blocking findings

None.

## Notes

1. `specs/agent-spec/spec.md`, "The trifecta rule": "a profile with an entry that allows private addresses SHALL count
   as `private` too" reads as unconditional. In design decision 3 and in `EgressProfile::counted_marks` it is only a
   default, and a profile's own `marks` replace it. Two things rely on that: the test step "Marked otherwise, it
   resolves" and the guide's `internal-registry`. Before archiving, add "unless the catalog marks it otherwise" there.
2. `EgressProfile::counted_marks` and `Marks::new`, `add` and `is_empty` are public but not in the design's Breakage
   list. They are small, and the handoff names them.
3. `Catalog::new` parses the upstream URL a second time with the new `url` dependency. It is correct, because
   `upstream_base` already checked the URL. A host helper in the door module would avoid the second parse.
4. `[egress.<name>]` keys are not checked at load time, so a key like `a b` loads but no spec can name it. Mounts and
   images behave the same way.

## Checked

- All 5 tasks are ticked, and their work is in the diff.
- All 7 scenarios have tests, and the spec round trip has one too.
- The rule order matches the design and the `Refusal` table.
- The upstream check refuses the upstream's host on any port, in any case, wildcards included.
- The new fields sit on `#[non_exhaustive]` structs.
- Contract version 4 is unreleased (`AGENTS_VERSION` is 2 at v0.36.3).
- The version is 0.37.0 everywhere it must be.
- The CHANGELOG has its summary and an Added entry.
- No protected docs are touched, and no generated reference is affected.
- The handoff and the builder's example message match the code.

## Not checked

I ran no tests, clippy or rustdoc, and I did not look at E2E or gate evidence.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
