# A26 — Small leftovers: flows and the ready-made actors

Source: the notes of the reviewers, 2026-12-24, split from A19 so that they can be done beside other tasks; the numbers
are those of A19. Each is a sentence, a comment or a few lines. Line numbers are those of the day: search for the text.

## Change

10. ADR 0058 says a grant notice that fails before its delivery frees the permit; A05 changed that. Give it the note
    that ADR 0103 and ADR 0054 got.
12. The doc comment of `Publish` in `crates/cicada-actors/src/topic.rs`: it sets the topic's watch on itself too.
    Regenerate the contract descriptions.
17. Lines over 120 columns that rustfmt leaves: `crates/cicada-actors/src/flow.rs:3914`, `topic.rs:176`,
    `tests/node_down.rs:2`, `examples/src/node_down.rs:5`.
18. `crates/cicada-actors/tests/permits.rs`, near `:1025`: the doc comment says that a `Withdraw` that names its own
    message is refused, and the test does not check it. Add the case.
34. `docs/guide/actors.md`, end of "When a step fails", and ADR 0113: `Step::take_place` with invalid needs returns a
    permanent error to the flow too. In the paragraph on `cleanup.failure()` "It is the same in every turn" now reads as
    if it meant the handled error.
35. A test: a step's error with a NUL or over 1,000 characters is cleaned and cut in the journal.
38. A test: a panic in one call of `step.all` fails the turn and saves nothing. `docs/guide/actors.md:1429`: after a
    panic the next try makes every call again *that is not saved yet*. ADR 0113 names ADR 0092 under Status too, since
    it changes when `rerun` is set.
52. After F01. `crates/cicada-actors/src/flow/handle.rs`, `result`: a run that ends between the last read and the
    deadline is reported as still running; with reads at 750 and 1,550 ms, `result(1500ms)` misses an end at 800 ms. Read
    once more at the deadline, with a test. `backlog/briefs/F01-flow-run-handle.md`, "Not taken", still lists `ensure` on
    `&dyn ActorCalls`, which was built.
57. After F04. The JSON sample of a dropped signal in `docs/guide/actors.md` has `"until": null`, while the example above it
    waits with `signal_timeout`, so the real entry has a time there. Leave the
    older comment lines of `crates/cicada-actors/src/flow.rs` that are over 120 columns: F07 waits with a branch that
    changes that file.
58. After C03. `docs/guide/design.md:340`, the reconcile pattern: say that the last attempt of a poll makes no outside call
    and arms the next step or ends the work, as a turn that is cut off seven times leaves nothing armed. A poll whose claim
    is lost five times (`crates/cicada/src/runtime/executor.rs:201`: the node crashes in its turn) fails without running the
    handler, so nothing of the actor's own helps there: name the watch or the supervisor that does.
59. After A32. `cicada.node-down` (`crates/cicada-actors/src/node_down.rs`) has no section under `cicada-actors` in
    `docs/architecture.md`. Line 345 there (the admin cancel of a running turn) is one line of 796 characters.
60. After F06. The docs say that a step with a policy of its own runs again after a turn past its maximum duration
    (`docs/guide/actors.md`, "`none()` is not at most once"; the doc of `Step::run_with`; ADR 0113). That does not hold
    for a closure that blocks its thread past the maximum and then returns: such a turn fails without replay, as
    `docs/guide/core.md` says, and the run stays `running` with nothing armed. Say so in one clause, with
    `spawn_blocking` as the cure. A test that a timeout of an asynchronous closure counts as an attempt; only a panic has
    one. `docs/guide/actors.md`, "When a step fails": a stray line break after "permanent. An error made".

Add what `backlog/progress.md` names under Found since for this area, when it is of this size.

## Done when

- [ ] Each point is done, or the report says why not.
- [ ] A test for 18, 35 and 38; the others change no behaviour.

## Check

```sh
cargo test -p cicada-actors --all-features
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Anything that needs a design or changes a contract hash.
