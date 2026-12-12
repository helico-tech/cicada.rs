# Design

The code review of `container-follow` (2026-12-12) found that Docker's follow stream panics when read again after it
ended, while the fake's keeps returning the end, and that three rustdoc texts do not cover `follow_logs`. Small and in
one crate; the cursor `Counter` stays as it is (see the proposal). Version: the next patch; nothing breaks.

## Decisions

1. **The Docker follow is fused.** `DockerRuntime::follow_logs` returns its `unfold` stream through `.fuse()`, so a
   poll after the end returns the end again, as the fake's does. The trait's rustdoc says so for every runtime: after
   its end, a follow keeps ending. Not taken: a flag inside the closure, which cannot help, as `Unfold` panics before
   it calls the closure again.

2. **Rustdoc.** `ErrorKind::Conflict` names `follow_logs` on a missing container; `ErrorKind::Unsupported` names
   `follow_logs` with a log driver that keeps none (its first item) and the trait's default. `FakeRuntime::fail_follows`
   says that a follow whose container already ended keeps its unread lines and its end, and gets no error.

3. **Tests.** The fake: the existing test in `fake.rs` that checks only `is_ready()` after a follow's end checks
   `Ready(None)` instead. Docker (`ContainerDockerTest`): `a_follow_gives_each_line_as_it_is_written_across_a_pause_and_ends`
   reads once more after the end and gets `None`, and so does the step that ends with `Unsupported` (the end after an
   error item). The first step's script sleeps a second before its stderr line, as Docker's two pipes can store that
   line before the stdout lines written just before it (found while building; the coordinator's decision).

## Breakage

- Nothing breaks; no doc blocks or guides change. Handoff: none needed beyond the changelog's `Fixed` entry.

## Design review

Round 1 (`container-follow-fixes.design.1`, ready for tasks). Notes taken: the version raise also rewrites
`docs/openapi.json` and `Cargo.lock` (task 2); the E2E steps named; the fake's existing test tightened; the reason
not taken corrected.
