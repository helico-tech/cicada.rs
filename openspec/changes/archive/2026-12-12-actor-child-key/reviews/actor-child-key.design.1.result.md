Verdict: not yet

## Blocking

1. **The fixture case shape clashes with the fixture rules** (design.md, decision 4). Every fixture list uses `name` as the case label: `cases()` in `crates/cicada/tests/fixtures.rs` asserts unique `name`s, and `openspec/specs/conformance-fixtures` requires "stable unique case names". Decision 4 uses `name` for the child name. An empty name, and two cases with one name on two addresses, then break the check, or the cases have no label. Ports read these fields and cannot change them later. Fix: `{name: <label>, address, child, key}`, or a similar field for the input, in the design, the ADR and the spec scenario.

## Notes

1. "A collision across parents fails loudly" holds only for `create_child` / `start_child_in`. An independent `create` / `start_in` with a colliding key reaches the other actor without an error. Say so in the ADR's Consequences and in the guide.
2. Keys repeat when the address and the name repeat, for example after a parent is deleted and created again, or when its counter starts again. That breaks `FlowRun.key`'s "never reused ... also after a delete", and the design guide's "give the next life a new key". The decision 5 rule should require a name that is unique across every life of the parent's key.
3. Handoff targets: no fixtures README exists. The prose to update is the `canonical.json` row in `docs/guide/http.md` (fixtures table). Also consider the addresses section of `docs/architecture.md`, as a portable rule. The conformance-fixtures requirement "Fixed fixtures are checked" lists what the suite checks; add a MODIFIED delta, or say why it is not needed.
4. State that a port must make the address canonical before hashing. Add a case with a non-canonical spelling (`a/%7e`) or say the cases use canonical text only. The spec text leaves out "UTF-8" and "canonical".
5. The proposal still has "To decide" for points the design settles. "It works for every ref" is vague.

## Questions for the owner

None.

## Not checked

No build or tests run. Of the later proposals, only `type-versions` was read: it does not touch addresses. Factory's current key code was not read.
