# Tasks

Spec only, `Crates: none`: the deltas in `specs/` are the change, and archiving applies them. Follow `design.md`.

- [x] 1. **Deltas.** `specs/container-outputs/spec.md`: the two modified requirements and the conformance requirement
  replaced, as the design says; reviewed in `container-outputs-spec-rustfs.design.1`.
- [x] 2. **Handoff.** `docs-handoff.md`: nothing of its own; the guide's lines are in the handoff of
  `object-store-e2e-rustfs`.
- [x] 3. **Finishing checks.** `openspec validate container-outputs-spec-rustfs --strict`; no code, so no cargo check.
