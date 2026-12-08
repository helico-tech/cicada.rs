# Design

The proposal asked whether one shared piece fits Cicada's own armed polls. It does not (decision 1), so this change
takes only the small findings of the 2026-12-08 reviews, with one behaviour fix in `Cleanup::give_back`, which puts
it in the normal lane. No guarantee, wire format, schema, actor contract or public signature changes: no ADR, and no
file in `docs/reference/contracts` changes.

## Decisions

1. **No shared poll piece (option c).** The armed timers of the two crates, with what each holds on its own:
   - **Container** (`cicada-containers/src/actor/mod.rs`: the `Poll` guard 640-648; `ask`, `rearm`, `arm` and
     `arm_after` 668-719; `backoff` 475-479; errors in `error` 1114, `logs` 1026, `collect` 1191 and `expire` 987).
     The only one that counts errors, backs off and gives up, and its four sites give up four ways, in that order: end
     `failed` (`runtimeErrors`) unless ended, a removal trying on; end with `(no logs: …)`; send the end with the error
     in its report; warn once and try on. A fifth limit, `COLLECT_TRIES`, counts the poll message's own failures.
   - **Node down** (`cicada-actors/src/node_down.rs` 314-353, 436-449): `Poll` every 10 s and `Rearm`; a failed read
     is kept as `lastProblem` and read again at the same interval. No count, back-off or limit.
   - **Heartbeat watch** (`heartbeat_watch.rs` 294-358), **placement** (`placement.rs` 2007-2058) and **scheduler**
     (`scheduler.rs` 277-286, 347-364): deadline timers (`Expire`, `Check`, `Tick`), each acting only as the armed id
     and armed again when lost (`Rearm`, or `Start` for the scheduler). A failure goes to the timer's retry policy;
     nothing counts in the state.
   - **Batcher** (`batcher.rs` 292-343) and **debouncer** (`debouncer.rs` 297-345): a `Flush` that any `Flush`
     triggers, with no guard. **Flow** (`flow.rs` 3346-3353, 3759-3767): `Continue`, with the flow's own retry policy
     and the `rerun` mark of ADR 0092.

   The proposal counted five; there are eight. The `LogArchiver` and `OrphanWatch` are loops outside turns, not armed
   polls. What the eight share is one step of 8 to 13 lines: cancel the armed message unless it is this turn's,
   self-send the timer, keep the id. Its state fields differ by contract (`armed`, `armedId`, `armedTick`; `due`,
   `nextPollAt`, `armed`, `nextRun` or none), and so do the guard (a sender check in three), the correlation id (three)
   and the retry policy (the flow's own). A helper for that step would save about 20 lines in `cicada-actors` and add
   about 10. Back-off, the error count and the give-up have one user, whose rules differ per site. The drift the
   proposal feared came from Factory's copies, which are gone. The shared part is too small for a public API, and too
   small to be worth a private one. No poll changes.

   Not taken: (a) a public piece in `cicada-actors`: its back-off has one user, and the owner declined a public helper
   (J10); (b) a crate-private piece: `pub(crate)` in `cicada-actors` cannot reach `cicada-containers`, the one user of
   back-off, and `#[doc(hidden)] pub` is public API under semver all the same. A state struct for the container would
   move the public fields `armed`, `due` and `errors` of `ContainerState`, a breaking change, and could change its
   contract hash. The container's copy of the shared retry policy (`retry_policy`, 491-494) stays: the rustdoc of
   `ContainerJob::MAX_TURN` gives it as the container's own, so it must not follow a change in `cicada-actors`.

2. **`give_back` checks the pool request first.** In `crates/cicada-actors/src/flow/pools.rs` the look for a main
   `{id}:release` (lines 258-262) moves below the check that the main entry `id` is a request to a permit or placement
   pool (263-274). A main entry `id` that is no such request then fails the turn for good also when the main journal
   holds an `{id}:release`, as the rustdoc of `give_back` and the actors guide ("pair only with a `take_*` step of the
   same `id`") already say. A run of a real take is unchanged: its request passes the check, and a main release still
   gives nothing. Upgrade: a cleanup in progress that replays such a misused `give_back` now fails for good and stays
   `cancelling`; the `Fixed` line in `CHANGELOG.md` says so, with the recovery: fix the cleanup code, then send a
   public `Continue`. Not taken: leave it (a misused `id` returns `Ok` and hides a code bug); `Release: now` (only a
   misuse hits it).

3. **Tests for the gaps the reviews found** (tests only, in `crates/cicada-actors/tests/`):
   - `flow_request.rs`: `cancel_flow` of a main request that named an existing run (`Target::existing`) fails for good
     and sends nothing: the second half of "Not a child", next to the `Target::create` case.
   - `flow_request.rs`: `start_child_in` twice for one key, the second time with another input: the run keeps its
     first input, journal and route, and the actor gets the first input's `FlowDone`.
   - `placement.rs`: `release` and `give_back` name the holder of the answer, not the request's message id, as
     `release_and_give_back_name_the_id_of_the_answer` in `permits.rs` does for permits.
   - `permits.rs`: the doc comment of `two_ensures_at_once_create_one_pool` says that the SQL stores' create race is
     the conformance test `s3_concurrent_creates_of_one_instance_create_it_once`, which every backend runs. Not taken:
     a SQLite copy of the test (it repeats S3).

4. **Rustdoc and comments.**
   - Prose doc lines of `cicada-containers` over 120 characters are rewrapped, ten of them: `lib.rs` 7 (190),
     `actor/mod.rs` 158, 303 (147), 439 and 1054, `actor/wire.rs` 67, `archive/mod.rs` 77, `fake.rs` 322, `spec.rs`
     421 (127) and `runtime.rs` 220 (123). Log strings, test JSON and code in doc examples (`outputs/memory.rs` 20)
     stay, as rustfmt does.
   - `FolderOutputStore`, "One process writes a root": values guard each other's writes only when their roots are
     the same path once made absolute (`std::path::absolute` resolves no link, and on Unix no `..`). A `..`, a link,
     or another letter case on a case-insensitive file system gives separate locks, so give every value of a root the
     same path.
   - The module doc of `tests/placement_duplicate.rs`: a later test there that sets a probe timeout turns the log
     capture on too, as tracing-core caches per process whether a log line is wanted.

## Size, lane and crates

Four tasks plus the finishing checks; the normal lane for decision 2. Crates: `cicada-actors` and
`cicada-containers` (rustdoc only), which meet the crates of `actor-last-turn` nowhere.

## Breakage

No doc block, link, guarantee row or skill route breaks, and nothing generated changes: no `CICADA_UPDATE_*` run.
The `give_back` text of `docs/guide/actors.md` already matches the fix, so the docs handoff asks for no prose. The
builder adds a `Fixed` line for `give_back` to `CHANGELOG.md`.

## Tests

On virtual time with `TestActors` (`#[tokio::test(start_paused = true)]`), besides those of decision 3:

- `permits.rs`: two cases in one loop, as `cancel_flow_of_a_run_that_is_no_child_or_of_a_long_id_fails_for_good` in
  `flow_request.rs` does: a `taker` run created with a ready-made journal (as `answered_as` does) whose main journal
  holds a step `permit`, once with and once without an entry `permit:release`; a `Cancel` without a `Continue`, so the
  main code never replays; its cleanup's `give_back("permit")` fails the turn for good (the error says "no request to
  a pool"), the pool handles nothing, and the run stays `cancelling`. Before the fix the case with the release ends
  `cancelled`.
- The existing `give_back` tests of `permits.rs` and `placement.rs` pass unchanged.
