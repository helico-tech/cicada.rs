Verdict: pass

## Blocking findings

None.

## Notes

1. `catalog.rs` `resolve`: a mount named twice in a spec is mounted once. The design does not say this; the handoff
   names it. Refusing a duplicate would be stricter.
2. `Catalog::new` does not check mount sources. Docker reads a `bind` source that is not absolute as a volume name.
   `agent-run`, which maps `MountKind`, could refuse it.
3. `ResolvedMount::read_only` is a public, deserialisable field, so a journaled `Resolved` can say `false`.
   `agent-run` should mount read-only whatever it says.
4. `Catalog::resolve`, a sync public method, is not in the design. It is a fair helper.
5. Landing: `sandbox-runner` on main also opened `## 0.36.0 — unreleased`. Merge into one section with one intro.

## Checked

- Tasks 1–5 are ticked and their work is in the diff.
- Every scenario of both requirements has a test. So do the task 3 round trips and the TOML read.
- Rule order matches decision 3. NUL is checked before depth. Depth is counted right (32 passes, 33 fails).
- Limits: the floors, the author's maximum (largest group, else the catalog's), and min(default, max) for an unset
  limit.
- Mount targets: normalised, and overlap is checked on a `/` boundary.
- `HarnessSpec` names match `cicada-sandbox`'s `RunFile`. The reserved `/in` names and the `.md` rule match the runner.
- 0.36.0 is in `Cargo.toml`, both skills, `plugin.json` and `openapi.json`. CHANGELOG has its entries. No protected
  docs are edited.
- The handoff is true to the code at head: the public items, the three doc examples, the `PT3H` message and
  `PACKAGES`.

## Not checked

I ran no tests, clippy or builds. I did not check that the merge with current main compiles.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
