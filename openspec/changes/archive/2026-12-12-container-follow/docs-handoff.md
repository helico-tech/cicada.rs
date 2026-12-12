# Docs handoff for container-follow

Version: 0.35.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`ContainerRuntime::follow_logs(name, cursor) -> Result<LogFollow, ContainerError>` follows a container's log as a
stream, for a follower outside a turn that shows a run's output within a second (a live view), instead of polling
`logs_since` every few seconds. `LogFollow` is `Pin<Box<dyn Stream<Item = Result<FollowedLine, ContainerError>> +
Send>>` (`futures-core`'s `Stream`; read it with any `StreamExt`). Each `FollowedLine` (`#[non_exhaustive]`,
`FollowedLine::new(line, next)`) holds the `LogLine` and `next`, the cursor `logs_since` would give after that line,
so a follower that keeps the `next` of the last line it kept goes on from there, with either call, without a gap or a
repeat.

- The stream gives the lines after the cursor, then each new line as it is written. It ends by itself after the last
  line of a container that ended, also one removed during the follow (Docker kills it first), and at once, empty, for
  a created one. An end looks the same in each case: call `inspect` after it to learn whether to call again.
- A missing container fails the call with `Conflict`. A log the runtime can never read (Docker's log driver `none`)
  gives `Unsupported` as the first item. A read error is the last item: call again from the last `next`. Dropping the
  stream closes the read.
- Same limits as `logs_since` (a line stamped before the cursor's second but written after it is missed, rotation,
  a line over 16 KiB comes in parts, a cursor after 2038 is `Other` on Docker). Not for a turn: it waits as long as
  the container runs.
- The default fails with `Unsupported`, so a host's own runtime compiles unchanged. `DockerRuntime` follows Docker's
  log with follow and timestamps, without bollard's 120-second request timeout.
- `FakeRuntime`: a follow gives the log's lines, then each `push_log` line, until `exit_with`, `stop`, `remove` or a
  `sweep` ends the container; `set_logs` during a follow changes only later calls. `Method::FollowLogs` and
  `Call::FollowLogs { name, cursor }`; `fail_follows(name, kind)` gives the open follows of `name` an error item of
  `kind` in place of their unread lines, then the end, so a test can make a follower restart.

Proved by the fake's tests in `crates/cicada-containers/src/fake.rs`
(`a_follow_gives_the_lines_there_are_then_each_new_one_and_ends_with_the_container`,
`a_follow_from_a_kept_cursor_starts_after_it_as_logs_since_does`,
`a_follow_of_a_missing_container_conflicts_and_of_a_created_one_ends_at_once`,
`a_follow_of_a_removed_container_gives_the_lines_before_and_ends`,
`a_failed_follow_gives_the_error_in_place_of_its_lines_and_ends`,
`a_follower_goes_on_from_its_last_cursor_after_a_broken_read`, the older-runtime test), by
`a_followed_line_carries_the_cursor_a_page_ending_there_gives` in `logs.rs`, and in the E2E class
`ContainerDockerTest` (`a_follow_gives_each_line_as_it_is_written_across_a_pause_and_ends`,
`a_follow_of_a_removed_container_ends_after_its_lines`,
`a_follow_of_a_missing_container_conflicts_and_of_a_created_one_ends_at_once`, and the follow in
`a_log_driver_none_is_unsupported_created_and_after_it_ran`).

## 1. Containers guide: a section on following a log as a stream

**Where.** `docs/guide/containers.md`, a new section after `Follow a log` (its anchor `#follow-a-log` is taken by
`logs_since`), such as `Stream a log`.
**Text.** When to page and when to stream: page with `logs_since` to keep a run's output in a store (the steps of
`Follow a log`); stream with `follow_logs(name, cursor)` to show it within a second, outside a turn. Keep the `next` of
the last line kept; a follow or a `logs_since` from it goes on without a gap or a repeat. When the stream ends, call
`inspect`: a running container means call again from the last `next` (the end was a created container that started
since, or a read that closed); an ended or missing one means done. Stop on `Unsupported`; on any other error item call
again from the last `next`, counting errors in a row. A sketch, from the fake's tests:

```rust
let mut follow = runtime.follow_logs("ci-run-7", cursor).await?;
while let Some(item) = follow.next().await {          // futures::StreamExt
    let followed = item?;                              // Unsupported first: stop
    show(&followed.line);
    cursor = Some(followed.next);                      // keep it to go on from
}
// Ended: inspect, and call again from `cursor` while the container runs.
```

A guide block needs `futures` (or `tokio-stream`) for `StreamExt` in the doctest crate, or a `std::future::poll_fn`
loop; no block is written yet.
**Caveats.** Not in a turn: it waits as long as the container runs. The limits of `logs_since` hold. A line over
16 KiB comes in parts, as Docker stores it.

## 2. Containers guide: the runtime calls table and `Write or wrap a runtime`

**Where.** `docs/guide/containers.md`, `Runtime calls` (the table), and `Write or wrap a runtime` (the list of
defaults and `A wrapper must forward every method`).
**Text.** A table row: `follow_logs(name, cursor)` | A stream of timed lines as they are written; see the new section.
Add `follow_logs` to the methods whose default fails with `Unsupported`, and to the methods a wrapper must forward.

## 3. Containers guide: `Test with the fake`

**Where.** `docs/guide/containers.md`, `Test with the fake` (the table of methods).
**Text.** A row: `fail_follows(name, kind)` | Breaks the open follows of a container with an error item. A sentence:
a follow streams the log's lines and each `push_log` until the container ends or is removed; `set_logs` changes only
later follows; script a failed call with `Method::FollowLogs`.

## 4. From the code review: a follow that ends while the container is created

**Where.** Section 1's text on what a follower does after an end.
**Text.** When `inspect` after an end still says `Created`, wait until the container runs (as the container actor
reports it, or by polling `inspect` every few seconds) before calling `follow_logs` again: each call on a created
container ends at once, so calling again at once loops without a pause.
**Caveats.** None.

## Blocking

None.

## Status

Ran, all passing: `cargo test -p cicada-containers --all-features`; `cargo clippy --workspace --all-targets -- -D
warnings`; `cargo clippy -p cicada-containers --all-targets --all-features -- -D warnings`; `cargo check -p
cicada-containers` alone and with each feature; `cargo fmt --all --check`; the E2E class `ContainerDockerTest` (45
passed); `cargo test -p cicada-examples --doc`, `--test docs` and `--test skill`; `cargo test --workspace` with
PostgreSQL; `openspec validate container-follow --strict`. No guide block breaks. The prose above is proposed; none of
it is written.
