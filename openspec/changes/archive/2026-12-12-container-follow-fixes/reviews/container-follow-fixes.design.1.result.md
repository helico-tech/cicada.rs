Verdict: ready for tasks

## Blocking findings

None. The panic is real: futures-util 0.3.34's `Unfold` panics when polled after `Ready(None)`. `.fuse()` fixes both ways a follow ends: the plain end, and the error item followed by `None` from `read?`.

## Notes

1. Fix `tasks.md` before the build. The version bump also changes `docs/openapi.json`, whose version comes from `CARGO_PKG_VERSION`, and `Cargo.lock`. Task 2 runs no `cicada-axum` test, so the batch gate would fail. Add `CICADA_UPDATE_OPENAPI=true cargo test -p cicada-axum --test openapi` and commit both files.
2. Decision 3 says "the E2E step", but three steps reach the end. Name `a_follow_gives_each_line_as_it_is_written_across_a_pause_and_ends`. Also read once more after the `Unsupported` error's `None` (container_docker.rs ~755), which is the error-end path.
3. Fake: `fake.rs` (~1122) already asserts `is_ready()` after the end. Tighten it to `Ready(None)` instead of adding a near-copy test.
4. Design "Not taken": a flag inside the closure could not help, because `Unfold` panics before it calls the closure. The wording is harmless.

## Questions for the owner

None.

## Not checked

I did not build or run anything. I did not check the `openspec validate` output.
