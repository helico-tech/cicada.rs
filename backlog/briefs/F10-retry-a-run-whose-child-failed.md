# F10 — A retry reaches the child run that failed

Source: the builder of F07, 2026-12-24. This task needs a design first. It adds its part to the ADR of F03.

## Problem

A flow that waits for another flow with `request_flow` gets the child's failure as a reply, and the reply is saved in its
journal. When the child fails, the parent usually fails with it. `run.retry()` (F07) on the parent then runs into the same
saved failure and fails again, and a retry of the child alone does not help either: the parent's wait is decided, so it
ignores the second outcome. The developer has to start both under a new key and repeats every step that had worked,
which is what F07 took away for a flow without children.

## Change

A retry of the parent goes on where the work stopped, which is in the child. The design decides how; two ways to look at:

- the parent's retry forgets the decided wait and the failed reply, sends the child a `Retry`, and waits again;
- the parent asks the child for its outcome again: a child that was retried by hand meanwhile answers with its new end.

Settle what happens when the child was deleted, was cancelled, or cannot be retried because its cleanup ran; when the
parent waited for several children and one failed; and when a child has a failed child of its own.

Take along, found in the last review of F07: the doc of `FlowMsg::Reply` (`crates/cicada-actors/src/flow.rs`) does not say
that an ended run that cannot be retried also gives back a late grant for its own request; the index row of ADR 0113
leaves out that it changes 0092; and the warning of a failed step in the log prints a reason of more than one line over
several lines.

## Done when

- [ ] A test on virtual time: a parent of three steps waits for a child that fails in its second step; one retry of the
      parent runs the child's second step again, and both end done; every step that had worked was called once.
- [ ] The same with a child of a child.
- [ ] A test for a child that cannot be retried: the parent fails with a reason that names the child and says why.
- [ ] `docs/guide/actors.md` says what a retry does with children; F07's sentence that names this limit goes.

## Check

```sh
cargo test -p cicada-actors --all-features
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

A container job or another actor that failed: a step that starts it again is the flow's own code.
