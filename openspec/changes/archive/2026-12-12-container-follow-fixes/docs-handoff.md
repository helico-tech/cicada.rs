# Docs handoff for container-follow-fixes

Version: 0.36.2. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A bug fix and rustdoc, with no API change; one caveat line for the containers guide (section 1).
`DockerRuntime::follow_logs` returned a stream that panicked when read again after its end; it is now fused, so a read
after the end gives the end again, as the fake's does, and the rustdoc of `ContainerRuntime::follow_logs` says so for
every runtime. The rustdoc of `logs_since` and `follow_logs` now says that the order between stdout and stderr is
Docker's, while the order within each stream holds. `ErrorKind::Conflict` and `ErrorKind::Unsupported` now name
`follow_logs`; `FakeRuntime::fail_follows` says that a follow whose container already ended keeps its unread lines and
its end, and gets no error. The `CHANGELOG.md` entry under `Fixed` covers it.

Proved by `a_follow_gives_the_lines_there_are_then_each_new_one_and_ends_with_the_container`
(`crates/cicada-containers/src/fake.rs`, now checking `Ready(None)`) and the E2E steps
`a_follow_gives_each_line_as_it_is_written_across_a_pause_and_ends` and
`a_log_driver_none_is_unsupported_created_and_after_it_ran` of `ContainerDockerTest`, which read once more after the
end.

## 1. The order of stdout and stderr in a container's log

**Where.** `docs/guide/containers.md`, where it describes `logs_since` and `follow_logs`.
**Text.** One line: the order within each stream holds; between stdout and stderr it is Docker's, which can store a
stderr line before stdout lines written just before it.
**Caveats.** Found in `ContainerDockerTest` (about one run in six before its script slept a second); the rustdoc of
`logs_since` and `follow_logs` says the same.

## Blocking

None.

## Status

One line of prose is proposed (section 1); nothing was prepared by the owner. Checks: `cargo fmt --all --check`;
`cargo clippy --workspace --all-targets -- -D warnings`; `cargo clippy -p cicada-containers --all-targets
--all-features -- -D warnings`; `cargo test -p cicada-containers --all-features` (460 passed); `cargo test -p
cicada-examples --test docs` (11 passed) and `--test skill` (18 passed); `openspec validate container-follow-fixes
--strict`; `ContainerDockerTest` in Docker, whose new reads after the end passed in every run. Its step
`a_follow_gives_each_line_as_it_is_written_across_a_pause_and_ends` now sleeps a second before its stderr line, as
Docker itself could store that line before the stdout lines written just before it; a test-only fix.
