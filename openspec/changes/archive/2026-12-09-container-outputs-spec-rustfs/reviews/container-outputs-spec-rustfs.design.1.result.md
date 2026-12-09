Verdict: ready for tasks

## Blocking

None.

## Notes

1. design.md, "Docs handoff": "the docs agent's 0.33.3 pass already names RustFS in the containers guide" is false at
   03134937. `docs/guide/containers.md:1048` ("MinIO and Azurite pass the E2E class") and `:1064` (emulator keys) still
   name MinIO, on `main` and on the `docs` branch. Items 1 and 2 of the archived `object-store-e2e-rustfs`
   docs-handoff.md cover both lines, so this change needs no handoff of its own. Reword it to "pending in the handoff
   of object-store-e2e-rustfs".
2. REMOVED plus ADDED moves the conformance requirement to the end of the spec, after "Retention removes old containers
   from an object store". I saw this when I archived a scratch copy. It does no harm. Accept it, or say so in Decision 2.
3. Decision 1, "No SHALL ... changes": the SHALL text of the conformance requirement does change, but only the store's
   name. "No obligation changes" would be exact.

## Questions for the owner

None.

## What I checked

- Diff of each delta block against the current spec. The only changes are the six MinIO-to-RustFS substitutions (lines
  369, 397, 410, 412, 416 and 423). The MODIFIED blocks and the ADDED block are otherwise the same as the current text.
  After the archive, no MinIO is left in the spec.
- Each statement against `e2e/tests/suite/object_store_docker.rs`. RustFS is pinned by tag and digest (33-34). The
  conformance check runs under two prefixes (271-275). Racing: one wins, seven get `Conflict`, every line is stored once
  (277-303). The probe leaves nothing (306-308). Remove (311-323). A wrong secret gives `Other`, "permission denied"
  (325-329). `InMemory` is covered by the unit test `check_create_only_passes_in_memory_and_leaves_nothing`.
- `openspec validate --strict` passes. Archiving a scratch copy applied +1 ~2 -1. I also tried RENAMED plus MODIFIED in
  a scratch copy: validate and archive both refuse, because the scenario "Racing nodes on MinIO..." is dropped.
  Decision 2's reason holds.

## Not checked

The E2E run (no Docker). The uncommitted state of the docs worktree, which lies outside the repository.
