# A33 — Small leftovers: containers and agents

Source: notes of reviewers on `crates/cicada-containers` and `crates/cicada-agents`, since 2026-12-24. Each is small; one
that turns out to be more than an hour's work goes back to the backlog as a task of its own.

## Points

1. After D01. `crates/cicada-containers/src/actor/mod.rs`, the deletion of stored outputs after `output_retention`: when the
   store does not answer, the first error is `debug` and the only warning comes at `max_errors`, while the changelog
   promises a warning at the first. Use `log_retry` there; `docs/guide/containers.md` changes with it.
2. After D01. `log_retry` and "the container ends failed" print the runtime's error as it is, so an error of Docker with
   line breaks spans several lines. Fold it as the turn log does (`one_line` in `crates/cicada/src/observer.rs`).
3. After D01. Two unwrapped lines: `crates/cicada/src/observer.rs:334` (a comment) and `docs/operations.md:267`.
4. After C03. A job that ends because its tries ran out logs no "the container ends failed" warning, as an end at
   `max_errors` does: one line in `cut_off` of `crates/cicada-containers/src/actor/mod.rs`, with a test.

Add what `backlog/progress.md` names under Found since for these two crates.

Notes on what was done:

- Point 1: the deletion never gives up, so the warning at the first error replaces the one at `max_errors`.
- Point 3: C03 had already wrapped the line in `docs/operations.md`; only the comment was left.
- From Found: `crates/cicada-agents/src/run.rs:556` is wrapped. `FolderOutputStore::read_logs` (A09)
  stays as it is: its doc names the limit. A27 did the other notes for these two crates.

## Done when

- [x] Each point is done, or the brief says why not. A change of behaviour has a test.

## Check

```sh
cargo test -p cicada-containers --all-features
cargo test -p cicada-agents --all-features
cargo test -p cicada-examples --test docs
```

## Out of scope

Anything that changes an API or a wire format.
