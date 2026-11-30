Verdict: ready for tasks

## Blocking findings

None.

## Notes

1. **A deleted run blocks the actor for good** (design 5). `ReplyTo::send` to a run that is gone rejects the end's commit (its rustdoc; architecture "a send to an absent actor still rejects it"). The guide's rule says the actor waits "until the target exists again", but a run never comes back. `Target::existing` and `Target::create` let the run go first. With `Target::child`, deleting the run deletes the actor before its `Remove` and leaves the Docker container behind (ADR 0057). Put one rule in the handoff and ADR 0085: keep the run until its container is removed. Prefer `Target::child`.
2. **Widening to `ReplyRoute` later breaks again** (design 2). ADR 0079 says that move changes the contract hash. So "a later change can widen" means a second contract break for every container job type. Say so.
3. **ADR 0085 should say why it differs from ADR 0081.** ADR 0081 keeps the reply out of the end's commit for exactly the reason in note 1. Design 5 gives the reason; the ADR should repeat it, not only "adds to".
4. **"No error" in design 4's "Not taken" is not quite right.** Under the strict rule the second flow's wait also stays open. The only difference is that the message fails, so an operator can see it. Reword.
5. **Spec gap, minor.** No scenario covers "the same route on a running container only re-arms".

## Questions for the owner

None.

## Not checked

That `Step::request` compiles with `Target::child` on `ContainerState<R>` (the `Serialize` bounds). Whether `cargo-deny` or the dependency-tree check flag `cicada-actors`' own dependencies (uuid, tokio time). Whether the HTTP sample checks in `crates/cicada-containers/tests` need new samples beyond the message sample named.
