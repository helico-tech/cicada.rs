# Design

`ContainerRuntime` gains `follow_logs`: a stream of a container's log lines from a cursor, open until the container
ends or the caller drops it. It is for a follower outside a turn (the transcript follower of `agent-transcripts`),
which shows a line within a second instead of polling `logs_since` every few seconds. No wire format, guarantee,
schema or actor contract changes, so no ADR. Version: a minor (a new public type), but nothing breaks.

## Decisions

1. **A boxed `Stream`.** `follow_logs(&self, name: &str, cursor: Option<LogCursor>) -> Result<LogFollow,
   ContainerError>`, with `pub type LogFollow = Pin<Box<dyn Stream<Item = Result<FollowedLine, ContainerError>> +
   Send>>` (`futures-core`, already a workspace dependency, becomes a plain dependency of the crate). A caller reads it
   with any `StreamExt`; a host's runtime can return a mapped stream of its client. Not taken: a callback per line (an
   async callback in a trait is awkward, and the caller loses its own loop); an `mpsc::Receiver` (forces every
   implementation to spawn a task).

2. **Each item carries the cursor after it.** `FollowedLine { line: LogLine, next: LogCursor }`, `#[non_exhaustive]`
   with `new`. `next` is the cursor `logs_since` would give after that line, so a follower that
   restarts, or switches between `follow_logs` and `logs_since`, goes on from the last line it kept, without a gap or a
   repeat (the limits of `logs_since` at a second's boundary stay the same).

3. **The stream ends by itself.** After the last line of a container that ended, the stream ends (`None`), also when
   the container was removed during the follow: Docker kills it first, which closes its log (review B1). A created
   container's stream ends at once, empty. An end looks the same in each case, so a follower calls `inspect` after it
   to learn whether to call again. Only a container missing when the call starts fails the call with `Conflict`. A
   container whose log the runtime can never read (Docker's driver `none`) gives `Unsupported` as its first item,
   as Docker answers the read with it; a read error is the last item, and the follower calls again from its last
   `next`. Dropping the stream closes the read. Not taken: a stream open until the caller drops it (every follower
   would watch `inspect` anyway); a `Conflict` item after a removal (an inspect after the end races a normal remove).

4. **A split line stays split (review note 1).** Docker stores a line over 16 KiB in parts, as `logs_since` says; the
   runner of ADR 0097 keeps its lines under that size, so no follower in the line needs to join them. Not taken: a
   `partial` mark, or joining in the runtime (each needs rules nobody uses yet).

5. **A default that fails with `Unsupported`**, as `logs_since` has, so a host's own runtime compiles unchanged. Not
   taken: a required method (breaks every host runtime for a feature few use).

6. **Docker.** Docker's log read with `follow` and `timestamps`, from the cursor's second, skipping the cursor's count
   as `logs_since` does, on a client without a request timeout: bollard's 2 minutes cover the wait for the response
   headers, and the follow must not depend on when Docker sends them (review note 2). **The fake.** The lines of
   the log after the cursor, then each line `push_log` adds, until the container ends (`exit_with`) or is removed;
   `set_logs` during a follow changes only later calls. `Method::FollowLogs` with `fail_next` fails the call, and
   `fail_follows(name, kind)` ends the open follows of `name` with an error item of `kind`, so a follower's restart can
   be tested.

## Breakage

- Nothing breaks: a default method, new types. `futures-core` is a new plain dependency of `cicada-containers`.
- Handoff: the containers guide: a section with a heading of its own (`#follow-a-log` is taken by `logs_since`): when
  to follow and when to page, the cursor, `inspect` after an end, outside a turn; `follow_logs` in the list of default
  methods and in "A wrapper must forward every method". No guide block breaks.

## Design review

Round 1 (`container-follow.design.1`, not yet): B1 a removed container's stream ends, `Unsupported` is the first item
(decision 3); B2 the proposal says a default method. Notes taken: `partial` dropped (Q1, decided in the loop), the
timeout reason, `inspect` after an end, the fake's hooks, the guide's heading and lists. The five-minute E2E scenario
is replaced by a pause of a few seconds.
