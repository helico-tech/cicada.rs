# A37 — Small leftovers: containers

Source: the notes of the reviewers of P02, A34, C02 and C04, 2026-12-24. Each is a sentence, a comment or a few lines.
Line numbers are those of the day: search for the text.

## Change

1. After C04. `Containers::run` with an output store (`with_store`) and the default `output_retention` of `None` leaves
   the stored log under `job-run-<random>`, and the actor that knew the key is deleted. Nobody can find that log again.
   Choose the smallest that is true: `run` deletes what it stored when nothing else will, or it does not store a log at
   all, or the guide says so where it says that `run` "leaves nothing behind" (`docs/guide/containers.md`, near `:145`).
   Say in the report why.
2. After C04. `crates/cicada-containers/src/calls.rs`, the warning of a container that is left: with `remove_on_end` off
   and an image that was not found there is no container, and the text still says to send a `Remove` first.
3. After C04. The delete in `Containers::run` is tried once, while the reads are tried again for a minute: one 503 leaves
   the actor. Try it again in the same way. A delete that was `Unavailable` may have been applied: the warning says
   "may".
4. A run that is asked for and dropped before its end leaves an actor under a key nobody knows. Say in the doc of
   `Containers::run` how to find it: the type `cicada.container` and its label or key prefix.
5. After P02. The doc comments in `crates/cicada-containers/src/actor/mod.rs`, near `:59` and `:65`, still carry version
   notes (0.22.1, 0.34.0). `docs/guide/containers.md` says that a job without a `VERSION` keeps its hash, which holds only
   while `CONTAINER_VERSION` is 0.
6. After A34. `images/agent/Dockerfile`, `cargo build --release` near `:32`: give it `--jobs 2`, as
   `sample-service/Dockerfile` has, with the same reason. Do not measure it again.
7. Lines over 120 columns that rustfmt leaves: `crates/cicada-containers/tests/warnings.rs:2`, `docs/guide/app.md:587`,
   `docs/adr/0086-one-actor-api-for-start-up-code.md:14`.

## Done when

- [x] Each point is done, or the report says why not.
- [x] A test for 2 and 3, and for 1 when behaviour changes.

## Check

```sh
cargo test -p cicada-containers --all-features
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

`collect` in `src/actor/mod.rs`: A07 waits with a branch that changes it.
