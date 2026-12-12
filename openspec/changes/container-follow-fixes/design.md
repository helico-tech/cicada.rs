# Design

The code review of `container-follow` (2026-12-12) found that Docker's follow stream panics when read again after it
ended, while the fake's keeps returning the end, and that three rustdoc texts do not cover `follow_logs`. Small and in
one crate; the cursor `Counter` stays as it is (see the proposal). Version: the next patch; nothing breaks.

## Decisions

1. **The Docker follow is fused.** `DockerRuntime::follow_logs` returns its `unfold` stream through `.fuse()`, so a
   poll after the end returns the end again, as the fake's does. The trait's rustdoc says so for every runtime: after
   its end, a follow keeps ending. Not taken: a state flag inside the `unfold`, which `.fuse()` already is.

2. **Rustdoc.** `ErrorKind::Conflict` names `follow_logs` on a missing container; `ErrorKind::Unsupported` names
   `follow_logs` with a log driver that keeps none (its first item) and the trait's default. `FakeRuntime::fail_follows`
   says that a follow whose container already ended keeps its unread lines and its end, and gets no error.

3. **Tests.** The fake: a follow read after its end returns `None` again (a unit test). Docker: the E2E step that
   follows a container to its end reads once more and gets `None` (`ContainerDockerTest`).

## Breakage

- Nothing breaks; no doc blocks or guides change. Handoff: none needed beyond the changelog's `Fixed` entry.
