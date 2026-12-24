# A06 — Node-down waits for a clear view; a topic watches its first subscribers

Source: audit 2026-12-24, finding 13, and one of the smaller findings. Confirmed by reading; not run.

## 1. After a store outage every healthy node is reported down

`publish` in `crates/cicada-actors/src/node_down.rs:356-384` reports a node dead when
`between(last_seen, as_of) >= DEAD_AFTER`. After a store outage longer than `DEAD_AFTER` every heartbeat is that
old. The monitor's turn runs before the nodes have written new ones, so it alerts for all of them.

**Change.** Alert only for a node that was already silent at the monitor's previous successful sample. Keep the time
of that sample in the state. When the monitor itself has not sampled for `DEAD_AFTER` or longer, treat this sample as
a new start: alert for nothing, and judge from the next one.

## 2. A topic never drops a subscriber it was created with

`crates/cicada-actors/src/topic.rs:196-266` calls `turn.watch(..)` only when it handles `Subscribe`. A topic created
with subscribers in its first state never watches them, so one that is deleted stays in the list for ever, and every
publish sends to an address that is gone.

**Change.** Watch the subscribers of the first state too: on the topic's first turn, or when it is created,
whichever the actor allows without a new message.

## Done when

- [x] A test on virtual time: three nodes heartbeat, the monitor's mailbox is paused for longer than `DEAD_AFTER`
      while the nodes go on, the mailbox resumes, and no node is reported down.
- [x] A test: a node that stops for good is still reported down, one sample later than today at most.
- [x] A test: a topic created with two subscribers, one of them is deleted, and the next publish reaches only the
      other and the list no longer holds the deleted one.

## Check

```sh
cargo test -p cicada-actors --all-features node_down topic
```

## Out of scope

The job graph accepting a late result from a deleted run of the same name: not planned (`backlog/progress.md`).
