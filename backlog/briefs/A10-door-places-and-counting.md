# A10 — The door takes a place before it reads a body, and counts what it started

Source: audit 2026-12-24, finding 14. Confirmed by reading; not run.

## Problem

The door is the sidecar of an agent run that holds the API key. In
`crates/cicada-sandbox/src/door/server.rs:606-645` it collects and parses a request body of up to 32 MiB
(`MAX_BODY = 32 << 20`) and only then takes one of its 8 places (`PLACES = 8`). Its container has 256 MiB by default
(`crates/cicada-agents/src/llm.rs:16-26`). Nine large requests at once pass that limit and the door is killed.

Usage changes only in `settle` (`crates/cicada-sandbox/src/door/count.rs:325-358`), when an answer ends. When the
door dies, the answers that were under way are never counted: the reported cost of the run can be below the bill by
up to 8 answers, with nothing that shows it.

## Change

1. Take the place before reading the body. A request that finds no place waits or is refused without its body in
   memory.
2. Make the bound hold: 8 places of 32 MiB is the whole default memory. Raise the door's default memory to 512 MiB,
   so that the bodies of every place fit with room for the answers.
3. Count a request when it starts: in `start`, add the cost it can be known to have (the input, priced as the budget
   check prices it), and correct it in `settle` to what the answer reports. A request that never settles stays
   counted at its start value.

## Done when

- [x] A test (`crates/cicada-sandbox/tests/door.rs`): with every place taken, a ninth request with a large body is
      held or refused before its body is read.
- [x] A test: a request is started and never settled; the usage file written at the end holds its start value.
- [x] A test: a settled request counts what the answer reported, not the start value on top of it.
- [x] The budget check still refuses a request that would pass the budget, counting the started ones.
- [x] `docs/guide/agents.md` names the door's new default memory and says that a started request counts.

## Check

```sh
cargo test -p cicada-sandbox --all-features
cargo test -p cicada-agents --all-features --test llm
```

## Out of scope

Streaming bodies to the upstream without holding them.
