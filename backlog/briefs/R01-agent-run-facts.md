# R01 — Read the facts of an agent run in one place

## Problem

Stop and transcript both search the journal for `START`. Files and transcript both build the container name. A run can have a key while waiting for placement, and a start request can end without the agent running.

## Change

Move the interpretation of the run's state and the naming of its container to the run module. Leave stop, file and transcript decisions with their readers (ADR 0149).

## Design

A private `RunFacts` in `crates/cicada-agents/src/run/facts.rs` borrows the existing state. Read setup, request, status and output facts independently, only as needed. Derive the actor address and runtime name there. Do not copy the journal, fetch actors, infer execution from a request or introduce a second lifecycle. Preserve each caller's error handling and the transcript's cached identity if the run disappears.

### What a caller sees

Nothing breaks. For example, an app with a `Cicada` client still stops an existing run by its run key, waits for
its end and lists its files. It need not know the key of the container.

```ts
const run = cicada.agentRun("scan-42");
await run.stop();
const end = await run.result({ timeoutMs: 600_000 });
console.log(end, await run.files());
```

No change to the Rust or TypeScript API, HTTP responses, transcript events, saved flow state, journal entries or
contract version. There is nothing to migrate.

### What the run knows

Move the readers' `RunState` alias (`FlowState<Value, Value>`) from `transcript` to `run` with `RunFacts`.
Each reader still fetches and deserializes the state. `RunFacts::new(&state)` only borrows it.

- `is_running()` means `Running`. `is_ended()` means `Done`, `Cancelled` or `Failed`. Neither includes `Cancelling`.
- `setup()` uses `state.result::<Setup>(SETUP).transpose()`. No saved step gives `Ok(None)`; a bad result gives
  the decode error, but only to a caller that asks for setup.
- Give `Setup` two methods in `facts.rs`. `container_address(containers)` parses the configured type and calls
  `ActorAddress::of` with the saved key. `container_name(prefix)` joins the prefix and key for the runtime and
  output store. A file read need not parse an actor type. A stop needs neither a prefix nor an output store.
- `requested()` looks for the id `START` in the main journal, not the door request or a cleanup entry.
- `not_started()` tests only for the exact output `outcome` string `notStarted`. `last_seq()` reads `lastSeq` as
  a `u64`. Absent or ill-typed fields give `false` and `None` respectively, without decoding a `RunEnd`.

### What the readers decide

- Stop returns 204 before reading setup unless the run is `Running`. Then read setup first, as today. Without a
  key or without a request return 409 `agent-run-not-started`; otherwise resolve the address and send `Stop`.
- Files use the name as soon as setup exists, even before a request. Without it the list is empty and a download
  finds no file. Keep the `/out/` filter, path checks, `complete` and missing-file hint in `route.rs`.
- The transcript reads setup only until it has cached the address and name. If the run disappears on a later poll,
  treat it as ended and read what remains by that identity. Do not invent a request or clear the last known sequence.
  An absent run on the initial lookup still gives `None`.
- An empty listing suggests removed outputs only with a request and no `notStarted` outcome. The transcript still
  compares the highest sequence seen with `lastSeq` when present; otherwise it uses the log cap or removed outputs.
- Keep `corrupt` in the routes and `unreadable` in the transcript. Leave runtime access and polling alone (R03).

Unit-test `RunFacts` on the four states in `Done when`. Through the stop route, check that an ended run with a
malformed setup result still answers 204. Keep the public route and transcript tests, including the failed image
pull with removed outputs: a request was sent but the empty transcript is not cut.

### Not chosen

- One eagerly decoded snapshot would make an irrelevant setup error fail a stop during cleanup or after the end.
- A `ran` flag would confuse a request with execution; only the transcript needs the missing-output rule.
- A shared actor lookup would tie a one-shot HTTP error to a stream's retry and disappearance rules.

## Done when

- [x] Inspect `route.rs` and `transcript.rs`: neither searches journal entries, decodes setup or run output fields, nor constructs container addresses or names.
- [x] Test facts before setup, with a key before a request, after a request with `notStarted`, and with a final sequence. Unneeded invalid setup must not break an ended run's stop.
- [x] Route and transcript tests retain early stop (409), cancelling or ended stop (204), files below `/out`, and detection of missing events. Keep the tests through the public interface.

## Check

```sh
cargo test -p cicada-agents
node --test typescript/test/agent-run.test.ts
```

## Out of scope

Changes to journal entries, state, guarantees, public interfaces, TypeScript, or the wire. Runtime eligibility is R03.
