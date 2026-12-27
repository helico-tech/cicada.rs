# Ready-made actors: choose a pattern

Host these types from `cicada::actors` (feature `actors`), create their instances, then send their public messages.
They use ordinary actor guarantees, watches and control effects from the [core](core.md).

| Need | Actor / type | Complete example |
| --- | --- | --- |
| Restart a child at fault | `SupervisorActor` / `cicada.supervisor` | [supervision](../../examples/src/supervision.rs) |
| Keep and redrive failed messages | `DeadLettersActor` / `cicada.dead-letters` | [supervision](../../examples/src/supervision.rs) |
| Send to existing subscribers | `TopicActor` / `cicada.topic` | [topic tests](../../crates/cicada-actors/tests/) |
| Send at recurring UTC slots | `SchedulerActor` / `cicada.scheduler` | [cron](../../examples/src/cron.rs) |
| Space deliveries at a shared rate | `RateLimiterActor` / `cicada.rate-limiter` | [rate_limit](../../examples/src/rate_limit.rs) |
| Keep the latest value of a burst | `DebouncerActor` / `cicada.debouncer` | [debounce](../../examples/src/debounce.rs) |
| Collect items into one delivery | `BatcherActor` / `cicada.batcher` | [batching](../../examples/src/batching.rs) |
| Notice that something stopped happening | `HeartbeatWatchActor` / `cicada.heartbeat-watch` | [heartbeat](../../examples/src/heartbeat.rs) |
| Tell people a node stopped heartbeating | `NodeDownMonitorActor` / `cicada.node-down` | [node_down](../../examples/src/node_down.rs) |
| Cap how many jobs run at once | `PermitsActor` / `cicada.permits` | [permits tests](../../crates/cicada-actors/tests/permits.rs) |
| Know which nodes offer room, and which went quiet | `PlacementActor` / `cicada.placement` | [placement tests](../../crates/cicada-actors/tests/placement.rs) |
| Run a graph of jobs given as data | `JobGraphActor` / `cicada.job-graph` | [job graph tests](../../crates/cicada-actors/tests/job_graph.rs) |
| Run a durable multi-step job | `FlowActor<F>` / host-chosen name | [flow_onboarding](../../examples/src/flow_onboarding.rs) |
| List the runs of flows, failed ones too (a projection) | `FlowRuns` / `cicada.flow-runs` | [flow_runs](../../examples/src/flow_runs.rs) |
| Start flows from a publication | `EventActor` / `cicada.event` | [flow_events](../../examples/src/flow_events.rs) |
| Answer an agent's tool call with an actor (in `cicada::agents`) | `ToolInboxActor` / `cicada.tool-inbox` | [an actor as a tool](agents.md#an-actor-as-a-tool) |

## Shared conventions

Use named refs such as `Scheduler::named("nightly")`; dead letters use `_` by convention.
Creating an existing instance leaves its settings and progress untouched. Pause/resume/delete use the core controls.
A delete drops stored work; already forwarded messages stay in their targets’ mailboxes.

`StoredMessage` holds a type name and JSON payload, without an address. Build it with
`StoredMessage::for_ref(&target, message)` for compile-time message-family checking.
[Contract references](../reference/contracts/) contain the exact state and message formats.

Forwarded deliveries get new ids and the forwarding actor as sender. Put reply addresses in payloads.
A submission’s retry policy governs the forwarding turn; the target’s policy is a separate setting.
Target retries do not pass through a limiter, debouncer or batcher again.

**A target that is gone.** This guide says in many places that a target, holder or caller that is gone or missing
rejects a commit or fails a message. That holds for a type without [`create_on_send`](core.md#create-an-actor). With it
the message creates the actor again and nothing fails: a topic, for example, then keeps a deleted subscriber until you
unsubscribe it.

**Headers of a request.** With a `CopyHeaders` observer on the node, an answer sent in the request's own turn carries
the request's headers anyway. The permit pool, the placement pool and the job graph also answer in later turns, caused
by another caller's message: a grant in another session's `Release`, a `gone` from an operator, job B's `JobStart` in
job A's `Result`. They keep the headers and correlation id of the request and put them on their own step
message, so the answer carries the requester's work id and correlation id. They keep every header except trace context,
within 1 KiB; a header that does not fit is skipped with a log line that names it, never its value. A request without
the header stores none, and its answer then gets the value of the turn that answers it: set the work id on every
message of a piece of work. With a propagator other than W3C, the trace headers are stored too, so those answers
continue the request's trace. The batcher, the dead letters, the supervisor and a debouncer's manual `Flush` cannot
keep a request's headers: put the work id in the payload there.

**Due time is a lower bound.** Pauses, queueing, outages and slow commits can make delivery late.
Each turn rewrites the state it changes: keep stored values small or store references to external data.

**Timers leave no outcome when done.** The actors' own timers are sent with `Retention::REMOVE_ON_DONE`:
the `Tick` of the [scheduler](#scheduler), the `Check` of the [placement pool](#placement-pool) and each member's
`Offer`, the `Poll` of the [node-down monitor](#node-down-alerts) and the `Poll` of the
[container actor](containers.md#the-container-actor). One that ends `done` leaves no outcome; a failed one is listed.
What a timer causes stays listed, such as a `Run` of the scheduler or an `Alert` or `Notify` of the pool, but
`cicada get caused` cannot reach it from its timer. The message a scheduler delivers to its target has no retention of
its own, so a host's poll sent by a scheduler is still listed
([timers without outcomes](../operations.md#timers-without-outcomes)).

## Message processing

Choose what should reach the target: accepted messages at reserved due times, the latest value after quiet, or a list.
These are three alternatives, not stages of one pipeline.

```mermaid
flowchart LR
    a["Signup"] -->|"Submit (Send)"| limiter["Rate limiter"] -->|"Send (due at slot)"| sms["SMS actor"]
    b["Document"] -->|"Submit (Reindex)"| debounce["Debouncer"] -->|"Reindex (latest)"| indexer["Indexer"]
    debounce -->|"Flush (when due)"| debounce
    c["Account"] -->|Add| batcher["Batcher"] -->|"Write { items }"| audit["Audit log"]
    batcher -->|"Flush (when due)"| batcher
```

Labels are the message variants from [rate_limit.rs](../../examples/src/rate_limit.rs),
[debounce.rs](../../examples/src/debounce.rs) and [batching.rs](../../examples/src/batching.rs):
`RateLimiterMsg::Submit` wraps `SmsMsg::Send`; `DebouncerMsg::Submit` wraps `IndexerMsg::Reindex`;
`BatcherMsg::Add` becomes `AuditLogMsg::Write`. A full batch sends during Add without waiting for Flush.
Due times do not bound execution time; a paused or busy target can run later.

## Supervisor

Use a supervisor only when a child can restart from its configured initial state.
**A restart deletes the old state, descendants and mailbox**; purged messages do not become dead letters.
Do not supervise dead letters or a topic whose subscriptions you must keep.

```mermaid
sequenceDiagram
    participant C as Mailer child
    participant S as SQL store
    participant P as Supervisor
    participant D as Dead letters
    Note over C: MailerMsg::SendMail fails
    C->>S: Commit terminal failure
    S->>P: SupervisorMsg::Failed (watch)
    S->>D: DeadLettersMsg::Failed (watch)
    Note over S: Failure + notifications<br/>commit together
    P->>S: Commit child restart + Restarted
    S->>P: SupervisorMsg::Restarted
    D->>S: Commit retained letter
```

The two watchers act independently. Restarting does not replay the failed message; an operator redrives its letter.
The diagram assumes a handler fault below the restart limit and both watches already configured.

Build `SupervisorState::new().child(Child::new(&ref, &state)?.start(message)?)`, create the supervisor, then send `Start`.
Each child starts independently in its own `StartChild` turn: create as a child, watch, send its start message.
An actor with another parent or no parent cannot be adopted.

| Child failure cause | Response |
| --- | --- |
| `handler`, `timeout` | Restart that child |
| `state` | Give up without deleting its state; escalate permanently |
| `refused`, `message`, `commit`, `node`, `claim-limit` | Leave it running |

A restart suppresses further failures of the same incident until `Restarted` is handled.
The default limit is 3 restarts in 60 seconds; `restart_limit` changes it. A window of `Duration::MAX` counts every
restart, so `restart_limit(5, Duration::MAX)` allows 5 ever. Exceeding it fails a supervisor message
as a handler failure, allowing a parent supervisor to restart its tree. A child that cannot start/read fails a
supervisor message permanently instead. Start attempts use 7 attempts with waits doubling from 1 s (63 s total waits).

Send `Start` again to recover a child that was given up or an interrupted restart. A child that stops/is deleted is
forgotten until a later restart of its supervisor. Only real store notifications drive failure handling; internal
messages count only when self-sent. A retry or a redrive of an old `Escalate` fails again while its child is still given
up, and does nothing after that. Host the supervisor with its child types to validate entries before creation.
See [the implementation](../../crates/cicada-actors/src/supervisor.rs) for incident and restart details.

## Dead letters

Set it up with `DeadLetters::ensure`: it creates the actor and watches every actor from it. Both keep
what exists, so call it at every start. This is the complete setup for a handler-free example host:

<!-- doctest
@@2
# async fn example(store: cicada::Store) -> Result<(), Box<dyn std::error::Error>> {
@@4
# Ok(()) }
-->
```rust,no_run
use cicada::ActorSystem;
use cicada::actors::{DeadLetters, DeadLettersActor};

let system = ActorSystem::builder(store).host(DeadLettersActor::with_capacity(1_000)?).build();
system.start().await?;
DeadLetters::default().ensure(&system).await?;
```

`ensure` takes any `ActorCalls`: an `ActorSystem`, the `Arc<dyn ActorApi>` of an `App` hook as `&*system`, or an
`ActorClient`, so a set-up script needs only the URL of a node. The same holds for the `ensure` of the scheduler, the
permits and the placement below. `DeadLetters::ensure` always watches every actor. For a narrower watch, such as one
type with `WatchTarget::parse("billing.*")?`, create the actor with `DeadLettersState::default()` and call `watch`
yourself.

Only store `Failed` notifications create letters. Capacity defaults to 1000, with the oldest dropped first.
Letters keep the message, error, cause, attempts, recorded time and notification sequence.

| Message | Result |
| --- | --- |
| `Redrive { message_id }` (`messageId` on the wire) | Send again with a new id, keeping payload/correlation; record `redrivenAs` |
| `Discard { message_id }` | Forget the letter |
| `DiscardAll { before }` | Forget the letters recorded before that time, or without `before` every letter |

A successful redrive happens once per letter. The new message has the sender of the failed one, so an actor that looks
at the sender takes it: a flow ends its wait with a redriven `Reply`. It does not restore the retry policy or the
headers. **Redrive while the outcome of the failed message is kept**, 7 days unless you [changed the
retention](core.md#configuration): after that the sender is the dead-letters actor, and a flow ignores such a `Reply`.
An invalid message/type or unreadable payload records `redriveError`; a missing target rejects the commit and leaves
the letter unchanged. A redriven failure becomes a new letter.

A redrive also marks the failed message as retried, while its outcome is kept. It then leaves the
[open failures](../operations.md#open-failures), and a bulk retry does not send it once more.

To clear the list after an incident, send `DiscardAll` from the command line. `before` is a store time, as in the
`recordedAt` of a letter; a letter recorded at that very time stays:

```sh
cicada send cicada.dead-letters/_ --type DiscardAll --payload '{"before": "2026-12-26T00:00:00Z"}'
```

**Check the spelling of `before`:** a message ignores a field it does not know, so `{"Before": …}`, or a `before` that
is `undefined` in TypeScript, clears every letter.

It forgets the letters only. The failed messages keep their outcomes, so you can still send those again with a
[bulk retry](../operations.md#retry-after-an-incident), or [dismiss them](../operations.md#dismiss-a-failure) too.

Payloads up to 61 levels deep stay in `payload`; deeper accepted payloads use compact JSON in `payloadJson`.
Exactly one field is present. In Rust, `LetterPayload::value()` decodes it on demand with exact numeric rounding.
Redrive applies current send checks; retained text does not make invalid/deep data sendable.
Legacy deep letters need conversion or discard: [upgrade procedure](../how-to/upgrading.md).

## Topic

```mermaid
sequenceDiagram
    participant U as Publisher
    participant T as Topic
    participant A as Subscriber A
    participant B as Subscriber B
    U->>T: TopicMsg::Publish (Note)
    Note over T: Commit one Deliver<br/>per subscriber
    T->>T: TopicMsg::Deliver { subscriber: A, message }
    T->>A: WorkerMsg::Note { text }
    T->>T: TopicMsg::Deliver { subscriber: B, message }
    T->>B: WorkerMsg::Note { text }
```

Here the published message is `WorkerMsg::Note`, as in [the topic tests](../../crates/cicada-actors/tests/topic.rs).
`Publish` and `Deliver` wrap that message; subscribers receive `Note`, not `Deliver`.
Each Deliver is a separate topic turn; neither subscriber is created by the topic.

Create `TopicState::default()`, send `TopicMsg::subscribe(subscriber)`, then `TopicMsg::publish(message)`.
`Publish` creates one self-sent `Deliver` per subscriber, so one broken subscriber does not block the others.
Deliveries carry the publication’s correlation id. Per-subscriber publication order holds unless a delivery, or a turn
at the subscriber, is retried: later deliveries can overtake it.

A subscriber whose handler calls something flaky, such as an outside API or a disk that can fill, subscribes with
`TopicMsg::subscribe_with_retry(subscriber, policy)`. Each delivery to it is sent with that policy, read when the
delivery runs, so a failed turn is tried again before the message fails into dead letters. Without a policy, the [one of
the subscriber's type](core.md#retry) counts, which is no retry unless the type says otherwise. Subscribing again keeps
the subscriber's place and replaces its policy (`subscribe` removes it); unsubscribing removes it.

A missing instance rejects its delivery and the topic drops that subscriber after the failure notification, also one
that was in the `TopicState` the topic was created with.
An unregistered type or unsupported message permanently refuses delivery but keeps the subscription: unsubscribe it
explicitly. The topic watches itself; forged notifications and non-self-sent deliveries do nothing.
One turn per subscriber per publication makes large fan-outs expensive.
[Source](../../crates/cicada-actors/src/topic.rs) and [wire contract](../reference/contracts/cicada.topic.json).

## Scheduler

Build `SchedulerState::new(schedule, &target, message)` and call `Scheduler::named(name).ensure(api, state)` from
start-up code. It creates the scheduler, or sends an existing one an `Update` with the state's schedule,
target, message and retry policy, then sends `SchedulerMsg::Start`. It is safe at every boot, and a changed
configuration takes effect. Of an existing scheduler only that configuration changes: its counts stay, and the state's
`next_run`, `armed_tick`, `runs` and `last_run` are ignored. A state without `retry` takes an old retry policy away: the
deliveries then follow the one of the [target's type](core.md#retry). `state.retry = Some(RetryPolicy::none())` asks for
one run, whatever the type says. `ensure` sends its `Start` without a correlation id, so after each boot the deliveries
carry none.
[The rustdoc of `Scheduler::ensure`](../../crates/cicada-actors/src/scheduler.rs) shows the call.
A slot takes two turns: `Tick` arms the next tick and queues `Run`; `Run` forwards the currently configured message.

| Message | Use |
| --- | --- |
| `Start` | Start or repair the tick chain; safe to repeat; a slot already due still delivers, unless its tick waits for a retry or was moved with a deliver-now |
| `Run` | Deliver now, even before Start, without moving the tick |
| `Update` | Replace supplied schedule/target/message/retry fields; `clear_retry` takes the retry policy away; a changed schedule rearms the tick, after a slot already due |

```mermaid
sequenceDiagram
    participant U as Caller
    participant Q as Scheduler
    participant T as Worker
    U->>Q: SchedulerMsg::Start
    Q->>Q: SchedulerMsg::Tick { slot } (when due)
    Note over Q: Tick commits next delayed Tick<br/>+ Run
    Q->>Q: SchedulerMsg::Run { slot }
    Q->>T: WorkerMsg::Note { text }
    Note over T: cicada-slot header<br/>identifies the UTC slot
    Q->>Q: SchedulerMsg::Tick { slot: next } (when due)
```

Here the configured target message is `WorkerMsg::Note`, as in [the scheduler tests](../../crates/cicada-actors/tests/scheduler.rs).
Without `state.retry`, a failure at the target follows the [retry policy of its type](core.md#retry). Scheduled
deliveries carry `cicada-slot` in UTC to the second; a manual `Run` has no slot. A target reads it with
`Scheduler::slot(turn.message())`: the slot of a scheduled delivery, or `None` for a manual `Run` and for a header in
any form but the one the scheduler writes (`2026-11-13T02:00:00Z`; an offset, a fraction, an unpadded form or a leap
second gives `None`). `SLOT_HEADER` names the
header for code that reads it by hand. Key work by the slot, so a delivery that runs twice does the work once. It
reads only the header, not the sender, so a relay or a test may set it, and a `CopyHeaders` observer that names
`cicada-slot` carries it to the messages the target sends.

Each delivery carries the correlation id of the message that last armed the chain: `Start`, or an `Update`
with a changed schedule (any other `Update` does not re-arm); a manual `Run` carries its own, and copied headers from a
`CopyHeaders` observer follow the same chain. Internal ticks must be self-sent and armed.

A late tick delivers once, then skips missed slots. A node that boots just before a slot does not lose it: `Start` and
`Update` let a tick that came due behind them run first. A failed Run does not stop future ticks; pause/delete an orphaned
schedule to stop repeated failures. Cancelling/purging the armed tick can stall the chain; send Start to repair it.
A retry/redrive of the old tick does not repair it. Never target the scheduler’s own Run: it creates an endless chain.
[Source](../../crates/cicada-actors/src/scheduler.rs).

### Schedule

`Schedule::every(seconds)` aligns intervals to the Unix epoch. `Schedule::daily(hour, minute)` uses UTC.
`next(time)` returns the first slot strictly after the given time. There are no cron expressions or time zones.

<!-- doctest
@@5
# Ok::<(), Box<dyn std::error::Error>>(())
-->
```rust
use cicada::time::Timestamp;
use cicada::actors::Schedule;

let now: Timestamp = "2026-10-02T10:15:30Z".parse()?;
assert_eq!(Schedule::every(3600)?.next(now), "2026-10-02T11:00:00Z".parse::<Timestamp>()?);
```

For work inside your own actor’s turn, use the [cron example](../../examples/src/cron.rs).

## Rate limiter

Create `RateLimiterState::new(count, period, burst, max_delay)` and send
`RateLimiterMsg::submit(&target, message, target_retry)`.
It reserves a GCRA slot and forwards atomically. Count/burst/period must be positive; max delay may be zero.
The interval rounds up to microseconds, and idle time restores the burst.

A slot exactly at `maxDelay` is allowed; a later slot is refused permanently. The limit counts from handling time,
excluding mailbox wait/commit. A failed forward reserves nothing; cancelling a forwarded message returns no capacity.
Forwarded messages keep the submission’s correlation id, but not its retention, and no header of it except those a
`CopyHeaders` observer on the node copies, as the forward is sent in the submission's turn.

**This shapes due times, not external API calls.** A paused or slow target can run several overdue deliveries close
together. Enforce strict external quotas at the call site. Replace the actor to change settings; existing forwards
keep their slots. [Example](../../examples/src/rate_limit.rs).

## Debouncer

Create `DebouncerState::new(quiet, max_wait)` with `0 < quiet <= maxWait`, then submit through
`DebouncerMsg::submit(&target, message, target_retry)`.
The latest target, message, retry and correlation id replace the previous submission together.
It keeps the trailing value only and checks the target at flush time.

Each submission rearms a timer at `min(now + quiet, firstAt + maxWait)`.
Public `Flush` sends the kept value, cancels the timer and clears the burst in one commit; an empty flush does nothing.
Headers/retention are not copied. A failed flush leaves everything intact; send Flush to recover a lost timer, or
submit a new value to replace the old one. A retried old Flush can flush a newer burst early.
Delete/recreate to change settings. [Example](../../examples/src/debounce.rs).

## Batcher

Create `BatcherState::new(&target, message_type, max_items, max_wait)`; `maxItems` is 1–1000 and max wait positive.
Send `BatcherMsg::add(item)` for each item. The target receives `{ "items": [...] }` in handling order.
Set the state’s `retry` for failures at the target. Item headers/correlation ids are not retained.

The first item arms a Flush timer. Filling the batch, an Add at/after the deadline, or a public Flush sends it and
clears it atomically. A stored batch therefore has fewer than `maxItems` items. A failed flush keeps the batch.
If the final Add cannot send, **that new item is not kept**; recover its failed message separately.

A cancelled/purged/failed timer can leave items stranded. Send Flush to recover; an Add before the old deadline does
not rearm it. A retried old Flush can send a newer batch early. Count limits do not bound bytes; keep items small.
Delete/recreate to change settings. [Example](../../examples/src/batching.rs).

## Heartbeat watch

Create one `HeartbeatWatch::named(...)` per watched thing, using
`HeartbeatWatchState::new(silence, &target, alarm)`. Silence must be positive and at most `MAX_DELAY`;
set `state.retry` for the alarm's target retry policy. Host `HeartbeatWatchActor` alongside the target type.
Settings are fixed: delete/recreate to change them; repeating create changes nothing.

| Message | Effect |
| --- | --- |
| `HeartbeatWatchMsg::Beat` | Set `lastBeatAt` to this turn's store claim time, replace the timer and become `alive` atomically |
| `HeartbeatWatchMsg::Expire` | Only the armed self-sent timer counts: enqueue the alarm and become `silent` atomically; an early timer rearms at the unchanged deadline |
| `HeartbeatWatchMsg::Rearm` | Replace an `alive` round's timer at its original deadline, keeping `lastBeatAt`; no effect in `waiting` or `silent` |

A newly created watch is `waiting`, with no timer. Send a synthetic Beat with creation to notice a thing that never
starts; this reports `alive` before any external activity. **One silence, one alarm:** expiry clears `armed`, keeps
`lastBeatAt` and arms nothing more. The next Beat starts another round without a recovery notification.

```mermaid
sequenceDiagram
    participant C as Caller
    participant I as Import
    participant W as Heartbeat watch
    participant O as On-call
    C->>I: ImportMsg::Start
    Note over I: Commit watch create<br/>+ first Beat
    I->>W: HeartbeatWatchMsg::Beat
    Note over W: Commit alive<br/>+ delayed Expire
    W->>W: HeartbeatWatchMsg::Expire (when due)
    W->>O: OnCallMsg::ImportSilent { partner }
    Note over W: Alarm enqueue + silent<br/>commit together
    C->>I: ImportMsg::FileImported { file }
    I->>W: HeartbeatWatchMsg::Beat
    Note over W: New round<br/>no recovery notice
```

[Example 19](../../examples/src/heartbeat.rs) allows 25 hours for a nightly import. The diagram assumes no Beat is
handled before the due Expire. Silence measures handled Beats, not external event or send time: mailbox order
`(deliverAt, seq)` decides a Beat/Expire race. Pauses, outages and slow commits can delay the alarm. It means one
committed enqueue per round; target handling/retries are independent and may repeat external effects.

**Recover a lost timer with Rearm.** Purge, pending cancellation or terminal timer failure can leave `alive` with a
stale `armed`: it proves neither a pending timer nor external health. Fix the cause, then send Rearm; an overdue
deadline becomes due immediately. It also replaces a retrying timer. Operator retry/redrive creates a new id and is
ignored, as are forged or superseded Expires. Ordinary policy retries keep the armed id. A Beat resets the deadline
and claims new activity; Rearm preserves the round. Purge/pending cancel sends no failure notice.

An unregistered target type or unsupported message permanently refuses expiry; a missing target rejects its commit.
A failed store read uses the timer's seven-attempt retry policy (1–32 s waits). Known rejected turns save no alarm or
state effects; uncertain acknowledgements follow ordinary core recovery. Target payload decoding can fail later,
after the watch is already silent. Active actions refuse a self-target; ignored messages remain no-ops.

Alarms have a fresh id, the watch as sender, the configured retry policy and no correlation id; normal observer
headers still apply. Alarm payloads may be at most 62 levels deep in a new watch state. Typed decoding checks round
consistency and deadline bounds; raw HTTP schema validation alone does not. See the
[wire contract](../reference/contracts/cicada.heartbeat-watch.json) and
[implementation](../../crates/cicada-actors/src/heartbeat_watch.rs) for exact fields and checks.

## Node-down alerts

Use one unpinned `NodeDownMonitor` (`cicada.node-down/_`) per store to publish observed node silence through a
[Topic](#topic). Unlike [Heartbeat watch](#heartbeat-watch), which counts explicit Beats from your jobs or devices,
this monitor reads Cicada's native node table. Nothing creates or starts it automatically.

1. Build a reader `ActorSystem` on the same store; never start it, so it writes no node row or heartbeat.
2. Host `NodeDownMonitorActor::new(reader)`, `TopicActor` and the receiver types. Every monitor host must read that
   same store.
3. Create the topic with `TopicState::default()` and subscribe the receivers with `TopicMsg::subscribe(receiver)`,
   or `TopicMsg::subscribe_with_retry` for a receiver that calls an outside system.
4. Create `NodeDownMonitor` unpinned with `NodeDownMonitorState::new(topic)?`, then send `NodeDownMonitorMsg::Rearm`.

[Example 22](../../examples/src/node_down.rs) supplies `start` for steps 3–4, including a pager that watches the
monitor. This host uses that setup; the example pager records at most 100 lines rather than contacting people:

<!-- doctest
# async fn example(store: cicada::Store) -> Result<(), Box<dyn std::error::Error>> {
@@12
# Ok(()) }
-->
```rust,no_run
use cicada::ActorSystem;
use cicada::actors::{NodeDownMonitorActor, TopicActor};
use cicada_examples::node_down::{PagerActor, start};

let reader = ActorSystem::builder(store.clone()).build(); // never start this reader
let system = ActorSystem::builder(store)
    .host(NodeDownMonitorActor::new(reader))
    .host(TopicActor)
    .host(PagerActor)
    .build();
system.start().await?;
start(&system).await?;
```

| Message | Effect |
| --- | --- |
| `NodeDownMonitorMsg::Rearm` | Start or replace the timer at the saved `nextPollAt`, due now on first start or when overdue; keep `alerted` |
| `NodeDownMonitorMsg::Poll` | Only the armed self-sent timer counts: read, publish new episodes and arm the next poll; an early timer rearms at the same time without reading |

Each due poll bounds its read to five seconds; the next is due ten seconds after the check ends. Pauses, outages
and queueing can delay it. A node row is dead when sample time minus `lastSeen` is **at least 120 seconds**. The monitor
alerts when a row was dead at two good samples in a row, so about ten seconds after it first finds it dead. A row
already dead at the first check alerts at the second.

The first good sample alerts for nothing, and so does one that comes 120 seconds or more after the last good sample.
After a store outage every row is old, because no node could write its heartbeat; the nodes have until the next sample
to write a new one.

Enqueues of `TopicMsg::Publish`, watermarks in `alerted`, `lastCheckedAt` and the next timer commit together, so
competing hosts or a replay do not duplicate a kept observation.

For each still-dead node id, `alerted` keeps its `(startedAt, lastSeen)` watermark. The same pair alerts no more
while kept; a newer heartbeat or a different `startedAt` alerts again once dead, even without an alive sample in
between. A successful check forgets absent and alive rows silently, with no recovery message. Deleting and recreating
the monitor resets this history.

Receivers declare `NodeDown(cicada::actors::NodeDown)` in a `#[serde(tag = "type")]` message family. The wire payload
contains `node`, `startedAt`, `lastSeen`, `detectedAt` and optional `hostname`, `cicadaVersion`, `label`.
`detectedAt` is the time of the sample that alerted, not the time of death. Topic chooses subscribers when it handles
`Publish` and checks membership again at `Deliver`. Successful publication proves neither receiver handling nor that
anyone was paged.

Check both parts of the monitor's health:

- **Watch for `Failed` and `Stopped`.** A missing topic rejects a poll's whole commit (cause `commit`), keeping no
  alert or state changes and losing the timer. Recreate the topic and subscriptions, then send `Rearm`. Purge or
  cancellation can also lose the timer without notifying a watcher. Retry/redrive copies, forged polls and superseded
  timers do nothing; use `Rearm`, which preserves history. Recreate a deleted monitor before rearming it.
- **Read `lastProblem` and `lastCheckedAt`.** Failed reads record `unavailable`, `timeout`, `invalid` or `tooManyNodes`
  and keep polling; these turns succeed, so watches say nothing. One invalid row, backwards sample time or more
  than 1000 rows rejects the whole sample: no alerts, with `alerted` and `lastCheckedAt` unchanged. A good sample
  clears `lastProblem`. The example's `read_problem` exposes it; `repair` restores the topic/subscription and rearms.

These are sampled observations, not proof of machine failure. Clean-stop removal and pruning can hide a row before
it is read; a heartbeat can race an alert; shared node ids share a row; HTTP workers have no row. A cluster with no
working store and polling monitor cannot alert. Never use an alert to move pins, claim work or fence outside effects.
The 1000-row cap bounds retained state, not the full node-table read; slow reads can suppress alerts indefinitely.

See the [wire contract](../reference/contracts/cicada.node-down.json),
[implementation](../../crates/cicada-actors/src/node_down.rs) and
[tests](../../crates/cicada-actors/tests/node_down.rs) for exact checks and recovery cases.

## Permit pool

Use a permit pool to cap how many jobs run at once across actors: a build farm, licensed workers, a machine with room
for N containers. One `PermitsActor` per pool (`Permits::named("builders")`, type `cicada.permits`) lets at most its
capacity of requests hold a permit; the rest wait in FIFO order. Each grant carries a number that only goes up per
pool, so the resource you guard can refuse work under an older number ([ADR 0058](../adr/0058-a-ready-made-permit-pool.md)).

1. Host `PermitsActor` (no settings) and set the pool up at every start with
   `Permits::named("builders").ensure(api, PermitsState::new(capacity, max_waiting)?)`, as
   `Scheduler::ensure` does for a scheduler; capacity and `max_waiting` are each 0 through 1,000, and a capacity of 0
   pauses the pool. It creates the pool, or sends an existing one a `Resize` with the state's capacity, and returns
   `true` when it created it. The resize grants to the head of the queue on a growth and revokes nothing on a shrink:
   holders over the new capacity keep their permits, and new grants wait until fewer hold. An existing pool keeps the
   `maxWaiting` it was created with, and its holders, queue and grant numbers. **Every start resets the capacity**,
   also one an operator set: a rolling deploy undoes a `Resize { capacity: 0 }` pause, so to keep a pause, start the
   nodes with a capacity of 0. Give every node the same settings: with different ones, the last `ensure` the pool
   handles wins. The [rustdoc of `Permits::ensure`](../../crates/cicada-actors/src/permits.rs) shows the call. A
   live pool's `maxWaiting` cannot change: a delete and create would drop the holders and restart the grant numbers at
   1, which then fence nothing.
2. Ask with a fresh request ID per attempt, such as `<job>-<attempt>`, and name the message type of the notices. The
   holder's family takes that type with a `PermitNotice`:

<!-- doctest
# use cicada::prelude::*;
# use serde::{Deserialize, Serialize};
# #[derive(Debug, Clone, Serialize, Deserialize)]
# struct Build { id: String }
# impl ActorRef for Build { const TYPE: &'static str = "build"; type Message = BuildMsg; }
# #[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
# struct BuildState { grant: Option<u64> }
@@9
# struct BuildActor;
# impl Actor for BuildActor {
# type Ref = Build;
# type State = BuildState;
@@12
# }
-->
```rust
use cicada::actors::{PermitNotice, PermitNoticeKind, Permits, PermitsMsg};

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum BuildMsg {
    Begin { attempt: u32 },
    Permit(PermitNotice),
}

async fn handle(&self, turn: &mut Turn<Self>, message: BuildMsg) -> HandlerResult {
    match message {
        BuildMsg::Begin { attempt } => {
            let request = format!("{}-{attempt}", turn.self_ref().id);
            let acquire = PermitsMsg::acquire(request, turn.self_ref(), "Permit")?;
            turn.send(&Permits::named("builders"), acquire)?;
        }
        BuildMsg::Permit(notice) if notice.kind == PermitNoticeKind::Granted => turn.state_mut().grant = notice.grant,
        BuildMsg::Permit(_) => {} // queued, refused or check: see the table
    }
    Ok(())
}
```

| Notice `kind` | What the holder does |
| --- | --- |
| `granted` | Start the work. Keep `grant` and pass it to the resource you guard |
| `queued` | Wait for `granted`; a repeated `Acquire` keeps the place in the queue |
| `refused` | The queue was full and nothing was recorded: try later or give up |
| `check` | An `Audit` asks. Release if the work is confirmed stopped, cancel if you gave up waiting, ignore it while working. Never start work on a `check` |
| `cancelled` | Only a flow run gets it, when a `Withdraw` or a `Cancel` ended its request before a grant; see **From a flow** |

3. When the work ends, send `PermitsMsg::Release { request, grant }`. A release with another grant number is ignored,
   so a late release of an earlier grant frees nothing.

Other messages: `Cancel { request }` takes a waiting request out of the queue and is ignored for a holder.
`Resize { capacity }` grants to the queue on a growth and revokes nothing on a shrink; new grants then wait until fewer
hold than the capacity; a pool set up with `Permits::ensure` gets the nodes' capacity back at every node start (step
1). `Audit` sends a `check` to every request of an actor in the books (a flow run gets none) and
frees nothing; it skips a holder that has not been told of its grant yet.

**From a flow.** A [flow](#flows) run takes a permit itself, without an actor that relays the notices
([ADR 0091](../adr/0091-a-flow-as-the-caller-of-the-pools.md)) with one call, `step.take_permit(id, &pool)`: it saves
the request `id` and its wait `{id}:wait`, without a deadline, and returns the pool's one answer as is: `granted` with
the grant number, `refused` when the queue is full, or `cancelled`. It never returns `queued` or an audit's `check`. The
request ID is the id of the request's own message, unique per run instance and attempt and kept by replay, so no step
draws one. Give the permit back with `step.release(id)` in the code that took it; it saves nothing unless the answer was
`granted`, so call it on every path:

<!-- doctest
# use cicada::prelude::*;
# use cicada::actors::{PermitNoticeKind, Permits, Step};
# async fn work(_task: String, _key: String) -> Result<(), std::io::Error> { Ok(()) }
# async fn hold(step: &mut Step, task: String) -> HandlerResult {
@@6
# Ok(()) }
-->
```rust
let notice = step.take_permit("permit", &Permits::named("agent-runs")).await?;
if notice.kind != PermitNoticeKind::Granted {
    return Err(HandlerError::permanent(format!("no permit: {:?}", notice.kind)));
}
step.run("work", |key| work(task, key)).await?;
step.release("permit").await?;
```

In the [cleanup](#cleaning-up-after-a-cancel), `cleanup.give_back(id)` gives back what the main code took, deciding by
the main journal alone. It does nothing when the run was cancelled before the take or the main code released, and
sends a `Release` for a main grant. When the main code had no answer yet, it sends a `Withdraw` under `{id}:cancel` and
waits under `{id}:wait`. The pool always answers a `Withdraw`, so the wait ends with `cancelled`, or with `granted` when
the grant crossed the cancel, and then it releases:

<!-- doctest
# use cicada::prelude::*;
# use cicada::actors::{Cleanup, Flow, Step};
# struct Agent;
# impl Flow for Agent {
#     const TYPE: &'static str = "agent";
#     type Input = String;
#     type Output = ();
#     async fn run(&self, _step: &mut Step, _task: String) -> HandlerResult { Ok(()) }
@@3
# }
-->
```rust
async fn on_cancel(&self, cleanup: &mut Cleanup, _task: String) -> HandlerResult {
    cleanup.give_back("permit").await
}
```

- **Ids.** `id` is at most 92 characters, as the helpers add `:wait`, `:cancel` and `:release`; a longer or invalid
  one fails the turn for good before anything is sent. These ids and the choice of request ID are stored in saved
  journals and never change. `release` and `give_back` pair only with a `take_*` step of the same `id`; a `release` in
  the cleanup of a main take, or a second `release` of a granted `id`, fails for good.
- **Moving to the helpers.** Code that moves from a hand-written request and wait to the helpers changes its step ids,
  which a running run cannot replay: drain its running runs, or give the flow a new type name.
- **A pool that fails.** A turn of the pool that fails, such as on a read of the store, is tried again: the messages of
  the helpers have a retry policy of 7 attempts over 63 seconds. A run cancelled while its request waits for such a
  retry ends at once: the `Withdraw` ends the request too, so nothing is granted later. A request whose last attempt
  fails is never answered: cancel the run.
- **Reading the answer.** `state.selected_reply::<PermitNotice>("permit")` reads the answer and
  `state.at("permit:wait")` its time ([a run's progress](#read-a-runs-progress)).

Answers carry the headers and the correlation id of the request. The rustdoc of `Step::take_permit` and
`Cleanup::give_back` has both parts, and the flow `Taker` in [permits.rs](../../crates/cicada-actors/tests/permits.rs)
tests them. For a request ID of its own, a flow requests with `PermitsMsg::acquire_with(&id)` and waits once, as the
flow `Agent` in the same file does; keep `.map_err(HandlerError::permanent)` on it, so a bad ID fails the run rather
than being retried. The helpers keep the first two rules below by construction; such code keeps them itself, and the
third holds for both:

- Wait without a deadline. A wait closed by a deadline, or lost in a join of the first, drops a later `granted`, and
  the run then holds that permit until it is deleted. To stop waiting, send
  `PermitsMsg::Withdraw { request, reply: cleanup.reply_to(&permit) }` and wait on the same request. A `Cancel` is for
  an actor that is no flow run: it does not answer when the request has not reached the pool's queue.
- Use one request ID per run instance and attempt. A request that repeats an ID in the books keeps the first target,
  so a second run never hears; so does a run created again at the same address whose request reaches the pool before
  the pool handled the old run's deletion.
- An operator's `Release` of a grant whose run was not told yet leaves the run's wait open: cancel the run instead.

A run may be deleted while its request is still on its way to the pool, and a new run may start at the same address. The
grant of the old request then reaches the new run, which did not ask for it and sends the permit back by itself. So
does a run that withdrew its request, when an operator retries that request later.

**What frees a permit.** Only a `Release` with the current grant number, or a grant notice that was refused or whose
target was gone before it ever reached its holder. A grant notice that fails for another cause, such as a read of the
store, keeps the permit and is sent again. No timeout frees a permit. A holder deleted after it got its number keeps the
permit: release before you delete a holder, or have an operator send `Release` with the number read from the pool's
state. A `Cancel` that loses the race to its grant does nothing; the holder then gets `granted` for a request it
cancelled, and must release it.

This does not hold for a flow run that acquired with a reply route (`take_permit` or `acquire_with`): the pool
watches the run, and its deletion frees its permit, or takes its request out of the queue, and grants the next waiter.
That happens also when work the run started still runs, such as a container a run deleted before its cleanup leaves
behind ([ADR 0085](../adr/0085-a-flow-as-the-caller-of-a-container-actor.md)): the pool may then grant past that work
until it ends. Delete a run only after its cleanup, or remove its container too. Rarely, a run deleted and created
again at the same address loses its permit or its queued request to the old run's `Stopped`, even with a fresh request
ID, when that `Stopped` turn is retried after the new run's request.

Every `Acquire` is answered in its own commit, so an `Acquire` whose target is gone records nothing. A repeated
`Acquire` answers the first `Acquire`'s target with the same grant. A request ID is forgotten at its release: reusing
it asks a new permit. Grants made later (by a release, cancel or resize) and each `check` go out in a turn of the
pool's own (`Notify`), so a holder that is gone fails only its own notice; each such notice costs the pool one more
turn. Bad input is refused for good with the state unchanged: a capacity above 1,000, a request ID that is empty,
over 200 characters or holds a NUL, a message type out of bounds, a target whose type is not registered or does not
take the message type.

**Who holds and who waits, and since when.** Read the pool's state. Each entry of `holders` and `waiting` has the field
`since`: the store time at which it got its permit, or joined the queue. A request that waited first gets a new `since`
with its grant. An entry that an older version of Cicada wrote has none. This lists the queue of a pool:

<!-- doctest
# use cicada::prelude::*;
# use cicada::ActorSystem;
# use cicada::actors::{Permits, PermitsState};
# async fn queue(system: &ActorSystem) -> Result<(), Box<dyn std::error::Error>> {
@@7
# Ok(()) }
-->
```rust
let address = Permits::named("builders").address()?;
if let Some(actor) = system.get_actor(&address).await? {
    let pool: PermitsState = serde_json::from_value(actor.state)?;
    for request in pool.waiting {
        println!("{} waits since {:?}", request.to, request.since);
    }
}
```

In TypeScript the pool has a [typed reference](typescript.md#ready-made-actors).

One permit per `Acquire`; there are no priorities, weights or expiry. See the
[wire contract](../reference/contracts/cicada.permits.json),
[implementation](../../crates/cicada-actors/src/permits.rs) and [tests](../../crates/cicada-actors/tests/permits.rs).

## Placement pool

Work that must run on a particular kind of machine needs to know which nodes offer room. A placement pool,
`cicada.placement/<pool>` ([ADR 0067](../adr/0067-a-placement-pool.md)), keeps what each node offers:
its labels, such as the processor kind or `docker`, and its number of places, renewed at an interval. A node that stops
offering is marked silent and gets no new places, and the pool's alert target hears of it once. Work asks the pool for
a place with its needs, labels a node must have, and gets the node to [pin](core.md#pin-an-actor-to-an-executor) its
actors to; it releases the place with its grant number when done.

1. Host `PlacementActor` (no settings) and set each pool up at every start with
   `Placement::named("runners").ensure(api, PlacementState::new(silence, max_nodes, max_waiting, max_holders)?)`:
   silence 1 second through 1 day, 1 through 1,000 nodes; the line holds 0 through 1,000 waiting asks,
   the pool 1 through 1,000 holders. It creates the pool, or sends an existing one a `Configure` with the state's four
   settings, and then always sends `Rearm`; it returns `true` when it created the pool. The `Configure` follows its
   rule (see **Changing the settings**). An existing pool keeps its alert target, nodes, holders and line; a state's
   `alerts` counts only when `ensure` creates the pool, so change the target with step 2. **Every start resets the
   four settings**, also ones an operator set with `Configure`: a rolling deploy undoes them, so change them in the
   configuration the nodes start with. Give every node the same settings: with different ones, the last `ensure` the
   pool handles wins. The [rustdoc of `Placement::ensure`](../../crates/cicada-actors/src/placement.rs) shows the call.
2. Send `PlacementMsg::alerts(&target, message_type)` to say where notices go; the last one stands, and without one no
   notices are sent.
3. On each member node, run a `PlacementMember` (see **The member** below) as an app task. It sends
   `PlacementMsg::offer(node, instance, labels, places)` every 15 s while its probe answers; keep the interval well
   below the silence.
4. From the work, send `PlacementMsg::ask(holder, needs, &target, message_type)`, and when it is done
   `PlacementMsg::release(holder, grant)`. A flow run takes a place with `step.take_place(id, &pool, needs)` instead
   (see **From a flow**).

This example hosts a pool and an operator actor on virtual time: one offer, an ask that is granted and released, then
silence:

<!-- doctest
# use std::time::Duration;
# use cicada::prelude::*;
# use cicada::test::TestActors;
# use serde::{Deserialize, Serialize};
# #[derive(Debug, Clone, Serialize, Deserialize)]
# struct Ops;
# impl ActorRef for Ops { const TYPE: &'static str = "ops"; type Message = OpsMsg; }
@@11
# #[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
# struct Notices { seen: Vec<PlacementNotice>, answers: Vec<PlacementAnswer> }
# struct OpsActor;
# impl Actor for OpsActor {
#     type Ref = Ops;
#     type State = Notices;
#     async fn handle(&self, turn: &mut Turn<Self>, message: OpsMsg) -> HandlerResult {
#         match message {
#             OpsMsg::Placement(notice) => turn.state_mut().seen.push(notice),
#             OpsMsg::Placed(answer) => turn.state_mut().answers.push(answer),
#         }
#         Ok(())
#     }
# }
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@20
# Ok(())
# }
-->
```rust
use cicada::actors::{
    Placement, PlacementActor, PlacementAnswer, PlacementAnswerKind, PlacementMsg, PlacementNotice, PlacementNoticeKind,
    PlacementState,
};

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum OpsMsg {
    Placement(PlacementNotice),
    Placed(PlacementAnswer),
}

let test = TestActors::builder().with(|node| node.host(PlacementActor).host(OpsActor)).build().await?;
test.create(&Ops, &Notices::default()).await;
let pool = Placement::named("runners"); // cicada.placement/runners
test.create(&pool, &PlacementState::new(Duration::from_secs(60), 1000, 100, 1000)?).await;
test.send(&pool, PlacementMsg::alerts(&Ops, "Placement")?).await;

// A member offers; `instance` is its NodeIdentity's, kept across restarts.
test.send(&pool, PlacementMsg::offer("factory-mac-1", "3f9c", ["arm64", "docker"], 4)?).await;
// Work asks for a node with both labels; the answer goes to the target as `Placed`.
test.send(&pool, PlacementMsg::ask("run-17", ["arm64", "docker"], &Ops, "Placed")?).await;
test.run_until_idle().await;
let answer = test.state::<_, Notices>(&Ops).await.answers.remove(0);
assert_eq!((answer.kind, answer.node.as_deref()), (PlacementAnswerKind::Granted, Some("factory-mac-1")));
test.send(&pool, PlacementMsg::release("run-17", answer.grant.unwrap())?).await; // the work is done

test.advance_time_by(Duration::from_secs(61)).await; // no offer within the silence

let seen = test.state::<_, Notices>(&Ops).await.seen;
assert_eq!((seen[0].node.as_str(), seen[0].kind), ("factory-mac-1", PlacementNoticeKind::Silent));
```

**Offers.** `node` is the id the member's node pins its actors under, and `instance` an id kept across restarts
(`NodeIdentity::instance`), so two machines offering under one node id can be told apart; each is 1 through 200 characters, not
blank, without NUL. Up to 32 labels of 1 through 100 characters are kept sorted and once; 0 through 1,000 places, where
0 keeps the node known but full. Each offer replaces the node's entry and records the store time of its turn as
`heardAt`, except an offer of another instance while the node is live.

**Two machines under one id.** When a second machine offers under the id of a live node with another `instance`, the
pool keeps the first machine's entry (labels, places, `heardAt`) and ignores the offer ([ADR 0069](../adr/0069-a-second-machine-under-one-node-id.md)).
It marks the node `conflict: {instance, at}`, with the other instance and the store time of its last offer, and tells
the alert target once with the kind `conflict`; further offers of other instances only update the mark. The mark ends
when the node goes silent, as the first machine stopped (the next offer, of any instance, then takes over the entry, as
for a replaced machine), or when the first machine offers one silence time after the last conflicting offer, as the
second stopped. A new conflict after that is told again. Fix it by giving each machine its own node id.

Two machines started from a copied identity folder (a copied file, a cloned disk, a restored backup) share the node id
and the instance, so their offers look like one machine. They also write one node row in turn, so each member reads its
node's row before every round ([ADR 0071](../adr/0071-a-duplicate-node-reported-by-its-member.md)): when
its host name differs from the one the node writes (`ActorSystem::hostname()`), the member skips that round's offer,
logs an error once per run of that duplicate host and sends the pool `Duplicate { node, host }`. The pool marks the node
`conflict: {instance, at, host}` and tells the alert target once with the kind `conflict`; while the mark has a host,
the node gets no new places and keeps its holders. A mark set only by reports ends one silence time after the last
report; one set by both an offer and a report is cleared when both would be, and going silent ends every mark. A report
of a silent node changes nothing, and one of an unknown node is refused for good. An operator can report by hand:
`cicada send cicada.placement/runners --type Duplicate --payload '{"node": "mac-1", "host": "mac-b"}'`.

- The pool only reports. Two machines under one node id also share that node's leases and its node row in the store:
  fix the hosts.
- A cloned disk with the identity copied is found by the member only when the two machines have different host names;
  clones that keep one host name are not told apart. Set `NodeConfig::hostname` to give a container a stable name.
- A redeploy under a new host name does not trip the check, as the old node removes its row when it stops; a crashed
  node's row lingers for at most one heartbeat of the new node (10 s).
- A member that draws a new instance at each start, rather than using `NodeIdentity`, makes a restart within the
  silence time a conflict: its offers are ignored until its old entry goes silent (alerts `conflict`, `silent`, then
  `back`).
- The notice does not name the other instance or host; read the node's `conflict` in the pool's state.

**One resource, two nodes.** Two nodes on one machine, each with its own identity, can share one resource, such as a
Docker daemon, and so offer its places twice. An offer can name the resource its places belong to with a key, and one
live node holds a key: the first live node whose offer recorded it
([ADR 0072](../adr/0072-one-live-holder-per-resource.md)). A second live node that offers the same key is ignored: a new
node is not added, and a known one keeps its last entry, so it goes silent if it keeps offering only that key. It is
listed in the state's `contested` with the key and the time of its last such offer, and the alert target gets one
`conflict` notice naming the ignored node. The entry goes one silence time after that node's last such offer, so a
later contest is told again. When the holder goes silent or is declared gone, the next offer of the key takes it.

- After a holder goes silent, its runs may still use the resource while the new holder gets new places: a brief
  overbooking.
- Offers without a key are not checked, and two keys for one resource are not told apart.
- A pool lists at most `maxNodes` contests; a new one past that is refused, as a failed `Offer`.

**The member.** Each node keeps its identity in a folder of its own with `NodeIdentity::load_or_create(dir)`: the first
start writes `placement-identity.json` with a node id (`node-` and 16 hex digits) and an instance, and later starts
read the same, so a restart is the same machine to the pool. Use `node_id()` as `NodeConfig::node_id`; a `--node-id`
flag or `CICADA_NODE_ID` still wins, and the member always offers the node's own id, the one its claims and pins use.
The probe says what the node can take now: `Some(Capacity::new(labels, places))` while the runtime answers, `None`
when it does not, and the node then goes silent at the pool by itself. Here Docker's
[`info()`](containers.md#the-runtimes-machine) is the probe:

<!-- doctest
@@28
-->
```rust,no_run
use std::sync::Arc;

use cicada::runtime::NodeConfig;
use cicada::actors::{Capacity, MemberSettings, NodeIdentity, Placement, PlacementMember};
use cicada::app::App;
use cicada::containers::{ContainerRuntime, DockerRuntime};

fn app() -> Result<App, Box<dyn std::error::Error>> {
    let id = NodeIdentity::load_or_create("/var/lib/factory/placement")?;
    let config = NodeConfig { node_id: id.node_id(), ..NodeConfig::default() };
    let runtime = Arc::new(DockerRuntime::new());
    let member = PlacementMember::new(Placement::named("runners"), id, MemberSettings::new(), move || {
        let runtime = runtime.clone();
        async move {
            let info = runtime.info().await.ok()?; // no answer: no offer this round
            let capacity = Capacity::new([info.arch.as_str(), "docker"], 4);
            Some(match info.id {
                Some(id) => capacity.resource(id), // one daemon counts once, however many nodes share it
                None => capacity,
            })
        }
    });
    Ok(App::new().node_config(config).task("placement", move |system, stopping| async move {
        let node = system.store_node().ok_or_else(|| anyhow::anyhow!("a placement member needs the store"))?;
        member.run(node, stopping.wait()).await;
        Ok(())
    }))
}
```

A round runs at the start of `run` and then every interval (`MemberSettings::with_interval` changes the 15 s; zero is
refused), and a slow round delays the next. An offer out of bounds and a send that fails, such as to a pool not created
yet, are logged and tried at the next round; only `stop` ends `run`, also while a probe or send hangs.

- Keep the identity folder per machine. A copied file, or a cloned disk that holds it, makes two machines one to the
  pool; the member's duplicate check above finds them only by their host names.
- `NodeIdentity` locks its folder (`placement-identity.lock`) while it or a clone lives; give it to the member, which
  keeps it while it runs. A second process on the same folder fails to start with `InvalidIdentity` whose `kind()` is
  `IdentityErrorKind::Locked`, and loading the folder twice in one process fails too while the first identity lives.
  The lock covers one machine only: on one host with a shared volume, a rolling deploy's new container fails with
  `Locked` until the old one stops. On a file system without locks, and in a read-only folder that holds the identity
  file but no lock file, it loads without a lock and logs a warning, so two processes there are not stopped; a
  read-only lock file that exists is still locked.
- The probe names the resource its places belong to with `Capacity::resource(key)`, here the daemon's id; see
  **One resource, two nodes**. A key is 1 through 200 characters without NUL; out of bounds, the member sends no offer
  and warns each round. Each node on a shared daemon still needs its own identity folder.
- A corrupt or unreadable identity file stops the start with `InvalidIdentity` (`IdentityErrorKind::Invalid`), which
  names the path; delete the file to take a new identity on purpose (a conflict until the old entry goes silent).
- The member cannot read the pool's silence: keep the interval below it.
- For a probe that may hang, set `MemberSettings::with_probe_timeout(timeout)` (zero is refused), below
  the interval. A probe that has not answered in time is dropped and the round sends no offer, not the last answer, so
  a runtime that hangs makes the node go silent at the pool, as one that does not answer; the next round asks again.
  The member logs one warning when probes start to time out and one info line when one answers in time again; a
  restart forgets this, so the first timeout after it warns again. Dropping the probe stops only what it awaits: a
  probe that blocks its thread without awaiting cannot be stopped, so await the runtime, or move blocking work to
  `spawn_blocking`, which then runs on. Without a timeout, the default, the member waits for its probe as long as it
  takes, and the rounds wait with it.

**Silence.** The pool arms one `Check` to itself at the earliest end of a live node's silence (`heardAt` plus the
silence), keeping its time in `armed` and its id in `armedId`. At the check each node past it becomes `silent`. Only
the armed check counts: one made due early by an operator marks nothing and arms itself again at the same time. A
silent node's next offer makes it `live` again. Silence counts from the store time an offer was handled, so a paused or
slow pool marks a node late, never early. A `Configure` with another silence re-arms the check at the new earliest end,
at once when that has passed.

**Alerts.** The target's family takes a variant such as `Placement(PlacementNotice)`, with the kind `silent` once per
silence, `back` when a silent node offers again, `conflict` once while a node's conflict mark lasts and once per
contest of a resource key (read `contested` for the key), and `full` once per full period of the pool (see **A full
pool**). `PlacementNoticeKind` is `#[non_exhaustive]`, so a `match` on it needs a wildcard arm. Each notice
goes out in a turn of the pool's own (`Alert`), so a target that is gone or does not take the message fails only that
alert; the node stays silent. During a rolling upgrade, a target on an older node that does not know a new kind fails
that alert for good, and nothing else.

**Asks.** `holder` names this attempt (1 through 200 characters, no NUL) and is unique among the pool's holders and
waiting asks: use a fresh one per attempt. Up to 32 needs of 1 through 100 characters are kept sorted and once. The
target's family takes the answer under the message type, such as `Placed(PlacementAnswer)`, in the ask's commit, so an
ask whose target is gone fails and records nothing. A node fits when it is live, has every need and has a free place
(its offered places minus its holders); the one with the most free places wins, ties going to the smaller node id.

| Answer `kind` | Meaning |
| --- | --- |
| `granted` | With `grant` and `node`: pin the work's actors to that node and keep the grant number |
| `queued` | The ask waits in the line |
| `refused` | With `reason`: `noNode` (no node of the pool, live or silent, has every need), `lineFull` (it must wait and the line is full) or `poolFull` (a place fits, but the pool holds `maxHolders` and the line is full) |
| `gone` | Later, with `grant` and `node`: an operator declared the holder's node gone; see below. Match it too if you match the kinds exhaustively |
| `cancelled` | Only a flow run gets it, when a `Withdraw` or a `Cancel` ended its ask before a grant; see **From a flow** |

A repeated ask of a holder answers `granted` again with the same grant and node, one of a waiting ask `queued`; both
keep the first ask's needs and target.

**The line.** An ask that only silent or full nodes could meet, or one that comes while the pool holds `maxHolders`,
waits. After every message the pool grants waiting asks in line order, but skips asks it cannot place now, so an ask for
a rare label does not hold up the others ([ADR 0068](../adr/0068-asks-in-the-placement-pool.md)); fairness is therefore
not strict. A grant from the line is told in a turn of the pool's own (`Notify`); if that answer is refused or its
target is gone, the place is freed again; if it fails for another cause, such as a read of the store, the place stays
held and the answer is sent again. A waiting ask stays until it is granted or cancelled, also when no node has its needs
any more, as a node may come back; there is no time limit, so send `Cancel` yourself when you need one.

**Since when.** Each entry of `holders` and `waiting` in the pool's state has the field `since`: the store time at which
it got its place, or joined the line. It works as in the [permit pool](#permit-pool).

**Releasing.** `PlacementMsg::release(holder, grant)` frees the place only when holder and grant match, so a late
release of an older grant frees nothing. `PlacementMsg::cancel(holder)` takes an actor's waiting ask out of the line and
does nothing for a holder; a flow run sends `Withdraw` (**From a flow** below).

**A deleted holder.** The pool watches the target of each holder and waiting ask with
[`watch_existing`](core.md#watches) while it holds or waits. When that actor is deleted, also before the pool recorded
its ask, every place held for it is freed and its waiting asks leave the line, once; freed places go to the line as
after a `Release`. So a holder actor need not release before it stops, but one that ends its work and lives on still
releases: only the target's delete frees its places. Places are freed per target, so two holders whose answers go to
one actor are both freed when it goes. The watch also tells the pool of every failed message of a target, each one an
ignored turn, so a target with many failing messages adds load. An ask whose target is the pool itself is refused for
good. The pool keeps at most one watch per distinct target, and only a `Stopped` the store wrote counts: one a client
sends changes nothing. Rarely, a target deleted and created again at the same address loses its entries to the old
actor's `Stopped`, even with a fresh holder id, when that `Stopped` turn is retried after the new actor's ask.

**From a flow.** A [flow](#flows) run asks for a place itself
([ADR 0091](../adr/0091-a-flow-as-the-caller-of-the-pools.md)) with one call, `step.take_place(id, &pool, needs)`: as
[`take_permit`](#permit-pool), with the request's own message id as the holder id and the needs sorted, each once. More
than 32 needs, or a need that is empty, over 100 characters or holds a NUL, fail the main code before anything is sent,
so its cleanup runs:

<!-- doctest
# use cicada::prelude::*;
# use cicada::actors::{Placement, PlacementAnswerKind, Step};
# async fn place(step: &mut Step) -> HandlerResult {
@@4
# let _ = node;
# Ok(()) }
-->
```rust
let answer = step.take_place("place", &Placement::named("runners"), ["docker"]).await?;
let (PlacementAnswerKind::Granted, Some(node)) = (answer.kind, answer.node) else {
    return Err(HandlerError::permanent(format!("no place: {:?}", answer.kind)));
};
```

The run gets exactly one answer: `granted` with the grant and the node, `refused` with the reason, `cancelled`, or
`gone` when its node is declared gone before the run was told of its grant. It never gets `queued`, and a repeat of a
waiting ask gets nothing. Pin the work's actors to `answer.node` with [`Target::pinned_to`](#sending-to-actors). A run
that was told of its grant hears nothing when its node is declared gone later: the pool frees the place, and the run
learns nothing. The pool watches the run as any target, so its deletion frees its place or takes its ask out of the
line. `step.release(id)` gives the place back, and `cleanup.give_back(id)` in the cleanup, as for a permit; a `gone`
answer leaves nothing to give back. The retries and a new run at the address of a deleted one work as for a permit. The
same rules on ids hold, and moving from a hand-written ask to the helpers changes the step ids. See the flow `Placer` in
[placement.rs](../../crates/cicada-actors/tests/placement.rs).

For a holder id of its own, a flow requests with `PlacementMsg::ask_with(&id, needs)` and
`.map_err(HandlerError::permanent)`, and waits once, as the flow `Seeker` in the same file does; its cleanup uses
`PlacementMsg::Withdraw { holder, reply: cleanup.reply_to(&place) }` and `PlacementMsg::release(holder, grant)`. The
cautions of the permit pool hold for it: no deadline on the wait, `Withdraw` and then wait on the same request in the
cleanup, one holder id per run instance and attempt, and cancel the run rather than `Release` a grant it was not told
of.

**Taking a node out of service.** Send `PlacementMsg::drain("factory-mac-1")?` to stop new places on a node while its
running work finishes. A draining node keeps its holders and its offers, and its own offers do not clear the drain, so
it outlives a restart of the member. Asks that only that node could meet wait in the line.
`PlacementMsg::undrain("factory-mac-1")?` gives it places again and grants the waiting asks that fit.

When a node's machine will not come back, declare it gone once its status is `silent`:
`PlacementMsg::gone("factory-mac-2")?`. The pool removes the node, frees its places and tells each of its holders a
`gone` answer with its `grant` and `node`, each in a turn of its own, so a holder whose target is gone fails only its
own answer; a flow run already told of its grant hears nothing (see **From a flow**). The holder decides: start the work
again elsewhere with a fresh holder id, or fail it. A later `Release` of that grant frees nothing, and waiting asks stay
in the line. `Gone` of a live node is refused, also one past its silence whose check has not run yet: drain it instead.
The node offering again is a new node, not draining and without holders. Drain, undrain or gone of an unknown node is
refused for good.

- `gone` means "your place is no longer counted": what ran there may still run, for example when the machine was only
  cut off. A holder that starts again elsewhere must cope with two copies of the work.
- A holder granted from the line but not yet told can hear `gone` for a grant it never saw, and its `granted` answer
  then never comes: handle a `gone` for an unknown grant.

**From the command line.** An operator drains, undrains, declares gone, releases and configures with the generic
`cicada send`,
which sends the same messages as the Rust constructors:

```sh
cicada send cicada.placement/runners --type Drain   --payload '{"node": "mac-1"}'
cicada send cicada.placement/runners --type Undrain --payload '{"node": "mac-1"}'
cicada send cicada.placement/runners --type Gone    --payload '{"node": "mac-1"}'   # only once the node is silent
cicada send cicada.placement/runners --type Release --payload '{"holder": "r1", "grant": 1}'
cicada send cicada.placement/runners --type Configure --payload '{"maxHolders": 8, "silence": "PT2M"}'
```

Read the pool with `cicada describe actor cicada.placement/runners` (`-o json` for JSON), `cicada get actor` or the
terminal UI. Its state shows `nodes` (per node id: `instance`, `status` `live` or `silent`, `draining`, `places`,
`labels`, `heardAt`, `resource` and `conflict`, whose `instance` you compare with the node's), `holders` (`holder`,
`grant`, `node`), `waiting`, the line in order, and `contested` (`resource`, `node`, `at`); a `Release` takes its holder id and grant number from `holders`. There is no
dedicated `cicada placement` command: the app layer does not depend on the ready-made actors, which are all operated
this way.

- `cicada send` answers once the message is accepted, not handled: a `Gone` of a live node, a `Drain` of an unknown
  node or an empty `Configure` is refused later, as a failed message of the pool. Add `--wait` to see that at once, or
  read `cicada get outcomes --status failed`.
- A payload that does not match the type's schema is refused at once with `422`, such as a `silence` given as a number
  rather than an ISO-8601 duration (`"PT2M"`).
- An operator's `Release` frees a place the holder may still use: release only a grant whose work you know has ended.

**Fewer places.** An offer with fewer places than holders keeps every holder, and new grants wait until holders
release; a silent node keeps its holders too.

**Changing the settings.** Send `PlacementMsg::Configure { silence, max_nodes, max_waiting, max_holders }` with the
fields to change as `Some` and the rest `None`; it takes the create's bounds and comes from anyone. A
message with no field set, or a value out of bounds, is refused for good and changes nothing. A lower limit removes
nothing: the nodes, holders, waiting asks and contests stay. Until the count is below the new limit, a new node is
ignored with the `full` notice, a new contest and an ask that must wait while the line is full are refused, and an ask
while the pool holds `maxHolders` or more is queued. A higher `maxHolders` grants waiting asks at once; a higher
`maxNodes` admits a new node at its next offer, which ends the full mark. A new silence re-arms the check: a shorter one
marks the quiet nodes silent in the next turn, a longer one moves the check later, and conflict marks, contests and the
full mark end one new silence time after their last offer or report.

- Keep the silence above the members' offer interval (15 s by default), or nodes flip between silent and back.
- A `Configure` that also raises `maxHolders` may grant a place on a node that the next turn marks silent.
- Unknown fields are ignored, so a misspelled field next to a valid one changes nothing: read the state afterwards.
- A pool set up with `Placement::ensure` gets the nodes' settings back at every node start, so a rolling deploy undoes
  a `Configure`: change the settings in the configuration the nodes start with.

**A full pool.** When the pool knows `maxNodes` nodes or more, an offer from a node it does not know is ignored
([ADR 0075](../adr/0075-a-full-pool-says-so-once.md)): the turn succeeds, the node is not added and no node entry
changes. The pool marks itself full in the state's `full` (`{node, at}`: the last ignored node and when) and tells the
alert target once with the kind `full`, naming the first ignored node; further ignored offers, from any new node, only
move the mark. The mark ends one silence time after the last ignored offer, or as soon as an offer adds a node, so a
pool that fills up again is told again. To let the node in, raise `maxNodes` with `Configure`
(`cicada send cicada.placement/runners --type Configure --payload '{"maxNodes": 20}'`) or declare silent nodes `Gone`;
the node is added at its next offer. A new node offering a resource key another live node holds is a contest first,
with its `conflict` alert. A known node renews also in a full pool. There is one mark per pool, not per
node: the notice names only the first ignored node of the period, the state the latest, and the pool cannot say how
many nodes were turned away.

**A lost check.** A purged, cancelled or failed `Check` leaves the pool without a timer. Anyone may send `Rearm`, which
replaces the armed check at the old time, at once when that passed, so repeated `Rearm`s leave one check.
`Placement::ensure` sends `Rearm` at every start, so a node start repairs a lost check too; on a pool with no live
node, no contest and no `full` mark it does nothing. A `Check` or `Alert` from anyone but the pool is refused for good,
and so are a `Notify` and a `TellGone`. An operator's retry or redrive of a `Check` ends `done` and changes nothing.

The pool answers no query: read its state like any actor's, with `ActorSystem::get_actor`, the operator commands or
the terminal UI. A message out of bounds is refused for good with the state unchanged; an offer from a new node to a
full pool is ignored with one `full` notice (see **A full pool**), and a known node's offer is handled as usual. Mind
these limits:

- Do not host the pool only on its member nodes: when they all go quiet, nobody runs the check, so nobody is told.
- Keep pools small and intervals gentle. At the bounds (1,000 nodes with 32 long labels each) the state is about
  3 MB, rewritten at each offer, and 1,000 nodes every 15 s is about 67 turns a second on one actor.

See the [wire contract](../reference/contracts/cicada.placement.json),
[implementation](../../crates/cicada-actors/src/placement.rs) and [tests](../../crates/cicada-actors/tests/placement.rs).

## Job graph

Use a job graph when the caller supplies the steps and their dependencies as data, and wants to inspect, cancel and
retry them job by job: a CI pipeline, media processing, an import. One `JobGraphActor` per run
(`JobGraph::named("run-7")`, type `cicada.job-graph`) starts each job once every job it needs succeeded, up to an
in-flight limit, takes one result per attempt and reports the run's end to a target. When the steps are fixed and
written as code, use a [flow](#flows) instead. ADRs [0059](../adr/0059-a-ready-made-job-graph.md),
[0060](../adr/0060-cancel-and-skipped-dependents-in-the-job-graph.md) and [0061](../adr/0061-retry-in-the-job-graph.md) record the decisions.

### Start a run

Host `JobGraphActor` (no settings) beside the worker and report types. Create the run with its graph and send `Start`
in one turn, so a run never exists without its start:

<!-- doctest
# use cicada::prelude::*;
# use serde::{Deserialize, Serialize};
# use cicada::actors::{JobGraphEnd, JobStart};
# #[derive(Debug, Clone, Serialize, Deserialize)]
# struct Builder { id: String }
# impl ActorRef for Builder { const TYPE: &'static str = "builder"; type Message = BuilderMsg; }
# #[derive(Debug, Serialize, Deserialize, JsonSchema)]
# #[serde(tag = "type")]
# enum BuilderMsg { Build(JobStart) }
# #[derive(Debug, Clone, Serialize, Deserialize)]
# struct Ci { run: String }
# impl ActorRef for Ci { const TYPE: &'static str = "ci"; type Message = CiMsg; }
# #[derive(Debug, Serialize, Deserialize, JsonSchema)]
# #[serde(tag = "type")]
# enum CiMsg { GraphEnded(JobGraphEnd) }
# struct CiActor;
# impl Actor for CiActor {
# type Ref = Ci;
# type State = NoState;
# async fn handle(&self, turn: &mut Turn<Self>, _: CiMsg) -> HandlerResult {
@@12
# Ok(())
# }
# }
-->
```rust
use cicada::actors::{Job, JobGraph, JobGraphMsg, JobGraphState};
use serde_json::json;

let ci = turn.self_ref().clone();
let builder = Builder { id: "pool-a".into() };
let jobs = vec![
    Job::new("build", &builder, "Build", json!({"ref": "main"}))?,
    Job::new("test", &builder, "Build", json!({"suite": "all"}))?.with_needs(["build"]),
];
let run = JobGraph::named(ci.run.clone());
turn.create(&run, &JobGraphState::new(jobs, 2, &ci, "GraphEnded")?)?;
turn.send(&run, JobGraphMsg::Start)?;
```

The constructor and the decoder refuse a bad graph, so it never becomes a run: a cycle (named by one of its jobs), a
need that names no job, is repeated or names the job itself, a repeated name, no jobs or more than 100, a name that
is not 1–64 ASCII letters, digits, `-`, `_` or `.`, a message, cancel or report type that is empty, over 200
characters or holds a NUL, an input over 16 KiB as JSON or deeper than 32 levels, and an in-flight limit outside
1–100. The graph is fixed for the run.

`Start` starts every ready job in graph order while fewer than `maxInFlight` run; a second `Start` changes nothing.
The limit counts the run's own running jobs; for a limit across runs, let the workers take a [permit](#permit-pool).

### Do the work

A job is a message to its target: the worker's family takes the job's message type with a `JobStart { run, job,
attempt, input }`, such as `Build(JobStart)`. Any actor can be a worker (a host actor, a flow, a container actor), and
one graph can mix types. The worker answers the run with `JobGraphMsg::succeeded(&start, output)` or
`JobGraphMsg::failed(&start, reason)`; the reason is cut to 2,000 characters.

<!-- doctest
# use cicada::prelude::*;
# use serde::{Deserialize, Serialize};
# use cicada::actors::JobStart;
# #[derive(Debug, Clone, Serialize, Deserialize)]
# struct Builder { id: String }
# impl ActorRef for Builder { const TYPE: &'static str = "builder"; type Message = BuilderMsg; }
# #[derive(Debug, Serialize, Deserialize, JsonSchema)]
# #[serde(tag = "type")]
# enum BuilderMsg { Build(JobStart) }
# struct BuilderActor;
# impl Actor for BuilderActor {
# type Ref = Builder;
# type State = NoState;
# async fn handle(&self, turn: &mut Turn<Self>, message: BuilderMsg) -> HandlerResult {
# let BuilderMsg::Build(start) = message;
@@4
# Ok(())
# }
# }
-->
```rust
use cicada::actors::{JobGraph, JobGraphMsg};

let result = JobGraphMsg::succeeded(&start, serde_json::json!({"artifact": "app.tar"}))?;
turn.send(&JobGraph::named(start.run.clone()), result)?;
```

Only a result that names a running job's current attempt is taken. Any other (an unknown job, a job that is not
running, another attempt, a late result) is refused for good with the state unchanged, and the store keeps it as a
failed message of the run, which [dead letters](#dead-letters) can keep. The sender is not checked, so a worker may
hand the work on to whoever reports. Key outside work by run, job and attempt.

Each job message goes out in a turn of the run's own (`Dispatch`). A gone target, a type no node registers, or a type
that does not take the message fails only that attempt, with the reason
`the job message was not sent (<cause>): <error>`, and the run goes on. The run watches itself, so every refused
`Result` or `Report` and every failed `Dispatch` costs it one more turn.

### Failures and skipped jobs

A failed job skips every waiting job that needs it, directly or through others: each becomes `skipped`, without an
attempt, in the commit of the failure. Jobs that do not need it still run, and ready jobs start after every change of
a job's status.

The run watches each job's target from the turn that sends the job message, and unwatches it once none of its running
jobs has it. A job ends `failed`:

- when its job message fails at the worker (the handler failed until its retries ran out, or refused it), with the
  reason `the job message failed at the worker (<cause>): <error>`;
- when its worker goes away (it stopped itself, was deleted or was removed with its parent), with the reason
  `the worker went away (<cause>)`. Every running job dispatched to that worker ends so.

Other failures of a shared worker change no job; each is one ignored turn of the run. Notifications a client sends
change nothing.

**What the run cannot see.** Work the worker handed on to another actor; a worker that took the job message and then
lost its outside work without failing a message, stopping or reporting; the failure of a later message of the worker.
Such a job stays `running`: give it your own deadline and send `Cancel`. So a target must stay until its job reports;
one that hands work on and then stops itself fails its job. A `Stopped` does not say which incarnation went away, so a
target deleted and created again before the run handles it fails a job dispatched to the new one. A worker that
reports and stops in one turn normally has its result taken, but when the run's turn on that result is rescheduled,
the `Stopped` overtakes it: the job ends `failed` and you can [retry](#retry-a-job) it.

### Cancel jobs

Send the run `JobGraphMsg::Cancel { job: Some("build".into()) }` to cancel one job, or `Cancel { job: None }` for the
whole run. Waiting and running jobs become `cancelled` in that commit; a running job's attempt ends with outcome
`cancelled` and reason `cancelled`. In the same commit the cancelled job's dependents are skipped, ready jobs start in
the freed slots, and the run may end. Ended and skipped jobs, and an ended run, are left alone, so cancelling twice
is harmless; an unknown job name is refused for good.

To tell a running worker, give the job a cancel message type, `Job::new(...)?.with_cancel_type("CancelBuild")`, and
let the worker's family take it: `enum BuilderMsg { Build(JobStart), CancelBuild(JobCancel) }`. A cancelled job whose
job message was sent is told in a later turn of the run (`SendCancel`), with `JobCancel { run, job, attempt }` and the
shared retry policy; a gone worker fails only that message, and the job is `cancelled` already. The worker stops the
work of that attempt only.

A job without a cancel type is not told: its outside work goes on, and its late result is refused. A job cancelled
before its job message was sent gets neither message. Cancel tells only the job's own target; a worker that handed
the work on passes the cancel along. A worker can get `JobCancel` before the `JobStart` of the same attempt, when its
turn on the job message is rescheduled: keep the cancelled attempts you saw and ignore their job messages.

### Retry a job

Send the run `JobGraphMsg::Retry { job: "test".into() }` to run a `failed` or `cancelled` job again. It waits again,
with its output cleared and its attempts kept, and starts with the next attempt number once its needs succeeded and a
slot is free, in the same commit when it can. The jobs skipped only because of it wait again too; a job that also
needs another failed or cancelled job stays skipped. An ended run goes back to `running`.

A `Retry` is refused for good with the state unchanged for an unknown job, a job that is not `failed` or `cancelled`,
and a job with a `failed`, `skipped` or `cancelled` need: retry the need first, as the reason says. The job graph has
no retry policy of its own and no cap: a host that retries automatically sends `Retry` from its own code, for example
from its report target on a failed end, and keeps its own count. A run keeps the last 20 attempts of each job.

A result of a replaced attempt is refused, so a worker always names the attempt of its `JobStart`. The cancel of a
replaced attempt can arrive after the `Retry`, even after the new attempt's `JobStart`: it must stop only that old
attempt's work. After many fast retries, an old attempt can drop out of the 20 kept before its cancel goes out; then
it is never sent.

### The end report

When no job runs and none can start, the run ends `succeeded` when every job succeeded, else `failed` when a job
failed, else `cancelled`. It sends `JobGraphEnd { run, end, status, jobs }` to the report target in a turn of its own;
the target's family takes it under the report type, such as `GraphEnded(JobGraphEnd)`. Each `JobReport` names the job's
`status`, last `attempt`, `output` and `reason`. A cancelled job that was dispatched has its attempt number and the
reason `cancelled`; a retried job cancelled before it started again shows its old attempt and no reason.

`end` numbers the run's ends. Keep, per run, the report with the highest `end`; one with the same `end` is a repeat.
Anyone may send `JobGraphMsg::Report` again, for example once a gone report target exists again, and it repeats the
same number. A retried run's next end has a higher number. Expect gaps, as an end reopened by a `Retry` before its
report went out is never reported, and compare `end` rather than the order of arrival.

See the [wire contract](../reference/contracts/cicada.job-graph.json),
[implementation](../../crates/cicada-actors/src/job_graph.rs) and [tests](../../crates/cicada-actors/tests/job_graph.rs).

## Flows

Use a `Flow` for a job whose durable progress is an ordered sequence of results.
Host it with `FlowActor::new(flow)` under the type name chosen by the flow.
Start a run with one call: `FlowRun::<F>::named(key).start(&api, input).await?` from any code outside a turn, which
gives a handle that [awaits the result](#start-a-run-and-await-its-result), or `run.start_in(turn, input)?` in an
actor's turn. Both create the run and send
`FlowMsg::Continue`, and both are safe to repeat while the run exists: the create keeps an existing run and its first
input, and an ended run ignores `Continue`. A `Continue` to a running run re-arms it, though, and counts its failed
attempts from zero again, so a host that calls `start` at every boot of a crash loop restarts that count each time.
Once the run is deleted or [removed](#removing-ended-runs), its key starts a new run, whose step keys repeat the old
ones. `start_in` creates an independent run, not a child: it outlives the actor that starts it, and the turn cannot
tell whether the run existed. `run.start_child_in(turn, input)?` starts the run as a child of the actor
instead, with the actor as its caller: deleting the actor deletes the run, and the run's outcome comes to the actor as
a message ([waiting for another run](#waiting-for-another-run)). `FlowMsg::start(route)` is the start that also asks
for the outcome.

A flow names its result type with `type Output`: `run` returns it once every step is done, and the run
saves it in `FlowState::output`. Use `type Output = ();` for a flow without a result. Where you create a run yourself,
build its state with `FlowRun::<F>::initial(input)`: the state is typed by the flow, so a wrong output type does not
compile. `FlowState::<_>::new(input)` also works, but its `<_>` pins the output type to `()` when nothing else does.
[flow_onboarding.rs](../../examples/src/flow_onboarding.rs) returns the workspace id it provisions.

The central part of [flow_onboarding.rs](../../examples/src/flow_onboarding.rs) is ordinary async code:

<!-- doctest
# use cicada::HandlerResult;
# use cicada::actors::Step;
# use std::time::Duration;
# use cicada_examples::steps::OnboardingServices;
# async fn run<S: OnboardingServices>(step: &mut Step, services: &S, email: &str) -> HandlerResult {
@@7
# Ok(()) }
-->
```rust
let account_id: String = step.run("create-account", |key| async move {
    services.create_account(email, &key).await
}).await?;
step.run("send-welcome", |key| async move {
    services.send_welcome(email, &key).await
}).await?;
step.sleep("cool-off", Duration::from_secs(60)).await?;
```

A closure returns the error of its call as it is: one of a client, of `anyhow`, a type of your own that implements
`std::error::Error`, or a `String`. **When a step does more than one thing**, its body has several `?`, and Rust must
know which error type they become. Name it at the end, `Ok::<_, HandlerError>(value)`. An HTTP call that is sent,
checked and decoded:

<!-- doctest
# use cicada::prelude::*;
# use cicada::actors::Step;
# use serde::{Deserialize, Serialize};
# #[derive(Serialize, Deserialize)]
# struct Workspace { id: String }
# async fn run(step: &mut Step, http: &reqwest::Client, account_id: &str) -> HandlerResult {
@@6
# let _ = workspace.id;
# Ok(()) }
-->
```rust
let workspace: Workspace = step.run("create-workspace", |key| async move {
    let request = http.post("https://api.example.com/workspaces").header("Idempotency-Key", key);
    let response = request.json(&serde_json::json!({ "account": account_id })).send().await?;
    let workspace = response.error_for_status()?.json().await?;
    Ok::<_, HandlerError>(workspace)
}).await?;
```

Without the name the compiler stops at an `Ok` with E0283, "type annotations needed".

[The flow replay diagram](patterns.md#durable-flows) shows the commit boundaries.

The code runs from the top on each execution. Saved results replay without rerunning their closures; only one new
step, sleep, send, request or wait runs per turn. **Code outside steps must be deterministic and free of external
effects**, except a log line under `!step.replaying()`. Put service calls, clocks and randomness inside steps.
Calls that do not need each other's results can [run side by side](#calls-side-by-side) in one turn.

Because `run` replays from the top, a log line between steps repeats on every turn. `step.replaying()`
tells a replay from the first time this point is reached: it is true while saved entries are ahead. Guard
a log line with it to write the line once per run. In a real flow the line is a `tracing` event, as in the rustdoc of
`Step::replaying`:

<!-- doctest
# use cicada::HandlerResult;
# use cicada::actors::Step;
# async fn head_of(_repo: String) -> Result<String, std::io::Error> { Ok("abc123".to_owned()) }
# async fn run(step: &mut Step, repo: String) -> HandlerResult {
@@7
# Ok(()) }
-->
```rust
if !step.replaying() {
    eprintln!("run of {repo} started");
}
let commit: String = step.run("fetch", |_key| head_of(repo.clone())).await?;
if !step.replaying() {
    eprintln!("{repo} fetched at {commit}");
}
```

The line is written at least once, not exactly once: a turn that fails before its commit, such as a step closure's
retryable error or a crash, writes it again in its retry. Never put an effect that must not repeat under it; use
`step.run`. Never use it for control flow: calling a `Step` helper only under `!step.replaying()`, or branching on it,
makes the next replay miss the journal, and the run fails for good. In `on_cancel` it reads the cleanup journal.

Each closure receives `<run address>/<step id>` as an idempotency key. It can run again after an uncommitted turn;
external effects remain at least once. `step.address()` is the run's address, also in a cleanup: use it
instead of parsing a key. Never reuse a run key for a different job, even after deletion or removal. A step that finds
or creates something in another system can ask whether it may have run before: see [find or
create](#find-or-create-in-another-system).

| Concern | Rule |
| --- | --- |
| Errors | A step is tried again until the last attempt of its [own retry policy](#a-retry-policy-for-one-step) or the flow's; a permanent error ends it at once. Then `step.run` returns the error: [handle it](#when-a-step-fails), or pass it on with `?`, which ends the main code: the cleanup runs, then the run is `failed` with the error as its reason |
| Business decisions | A yes or no: handle the step's permanent error. Data to branch on, such as a decline code: save a successful value such as `Result<T, Decline>` |
| Timeouts | External call: timeout/select inside its step closure, never around `step.run`. Reply: `step.wait_timeout` |
| Find or create | Read `step.may_have_run()` before the step and move it into the closure. When it is true and nothing is found, save that, take a `step.sleep` of the call's timeout plus the list delay, and look again in a new step under the same rule; fail after a few rounds. Never branch flow code on `may_have_run` itself |
| Replay compatibility | Keep entry order, ids, kinds and result types stable for in-progress runs |
| Ids and size | Unique ids shared by steps, sleeps, sends, requests, waits and signals; only signals may repeat a name; 1–100 chars of `A-Za-z0-9._~-:`, at most 1000 entries |
| Recovery | Public Continue rearms a running or cancelling run in its active phase; never restarts a done, cancelled or failed run. A failed run goes on with a [retry](#retry-a-failed-run) |
| Completion | Done, cancelled and failed runs refuse a `Signal` and ignore all other flow messages, except that a failed run can be [retried](#retry-a-failed-run) and keeps replies for that, a run started with a reply route sends its outcome once per end, a due `Remove` removes the run, and a pool's grant that the run has no use for goes back to the pool; cancelling runs ignore Cancel. Progress, the output of a done run and the reason of a failed run stay until deletion, or until the flow's [keep](#removing-ended-runs) passed |
| Send delivery | One enqueue per committed entry; the target's execution is at least once, with the [retry policy of its type](core.md#retry) but for the steps of a [permit](#permit-pool) or a [place](#placement-pool) |
| Waiting | Single waits or joins of up to 100 requests, for all replies or the first; optional saved deadlines, stable committed outcomes. [Signals](#signals-waiting-for-a-person) for a value from outside |
| Available | Steps, [parallel calls](#calls-side-by-side) of up to 100, sleeps, sends, requests, waits, joins, signals, cancellation and its cleanup |

Only the armed Continue executes the flow; a public poke first replaces/arms it. Default retry is 7 attempts with
waits doubling from 1 s. A replay mismatch is permanently refused. A journal supplied at creation is trusted progress.
Input schema changes affect the contract; step-code changes can break replay **without changing the contract**.
Drain old runs or use a new flow type. See [the flow source](../../crates/cicada-actors/src/flow.rs) for the journal
API.

A flow has `const VERSION: u32` (default 1), its type's [version](core.md#change-a-type): raise it when
`Input` or `Output` changes, so a node with the new code takes the type over
([ADR 0100](../adr/0100-a-version-per-type.md)). Cicada's own part of the contract, the messages and the journal in
the state, has its own number, `cicada::actors::flow::FLOW_VERSION`, the type's base version. Cicada raises it when
that part changes; a host never does. Each raise changes every flow's hash once, and its contract
replaces the registration in a rolling upgrade, without a change of the host's `VERSION`. Record flow snapshots again
after such an upgrade: they show `FLOW_VERSION` as `"baseVersion"`, now 3. The test flow `RaisedSignUpFlow` in
[wire_formats.rs](../../crates/cicada-actors/tests/wire_formats.rs) sets `VERSION`. A version does not help a changed
step order or id: running runs still fail their replay, so drain them or use a new type name.

Only the flow code's errors end a run. Replay mismatches, values that cannot be saved, failures while applying an
entry, killed turns and panics fail the turn, and the run is then stuck: fix the cause and
[move it on](#find-a-stuck-run-and-move-it-on).

### Start a run and await its result

`start` takes an `ActorSystem`, an `ActorClient` or the `ActorApi` of an `App` hook (`&*api`), and returns a
`FlowHandle`. This code has only the URL of a node, and the flow type `Onboarding`:

<!-- doctest
# use cicada::prelude::*;
# use cicada::actors::{Flow, Step};
# struct Onboarding;
# impl Flow for Onboarding {
#     const TYPE: &'static str = "onboarding";
#     type Input = String;
#     type Output = String;
#     async fn run(&self, _step: &mut Step, user: String) -> Result<String, HandlerError> { Ok(user) }
# }
# async fn onboard() -> anyhow::Result<()> {
@@15
# Ok(()) }
-->
```rust,no_run
use std::time::Duration;

use cicada::ActorApiError;
use cicada::actors::{FlowOutcome, FlowRun};
use cicada::client::ActorClient;

let client = ActorClient::new("http://localhost:8080");
let run = FlowRun::<Onboarding>::named("user-42").start(&client, "ann@example.test".to_owned()).await?;
match run.result(Duration::from_secs(30)).await {
    Ok(FlowOutcome::FlowDone { output, .. }) => println!("workspace {output}"),
    Ok(FlowOutcome::FlowFailed { reason, .. }) => println!("failed: {reason}"),
    Ok(FlowOutcome::FlowCancelled { .. }) => println!("cancelled"),
    Err(ActorApiError::TimedOut(why)) => println!("{why}"), // the run goes on
    Err(e) => return Err(e.into()),
}
```

| Call | Gives |
| --- | --- |
| `run.result(timeout).await` | How the run ended, at once when it has ended already. A failed run is an `Ok` |
| `run.status().await` | The `FlowStatus` now |
| `run.signal(name, &value).await` | The message's id, once the [signal](#signals-waiting-for-a-person) is queued |
| `run.retry().await` | Nothing, once the [retry of a failed run](#retry-a-failed-run) is queued; `result` then waits for its new end |
| `run.cancel().await` | Nothing, once the `Cancel` is queued; `result` then waits for the [cleanup](#cleaning-up-after-a-cancel) |
| `run.created()` | Whether this `start` made the run, or found it and kept its first input |
| `run.run()` | The `FlowRun`, for other calls such as `client.state(run.run())` |

- **A run somebody else started.** `FlowRun::<F>::named(key).handle(&api)` gives the same handle without a call.
- **A timeout changes nothing.** `TimedOut` says what the run was doing; call `result` again to wait on. The wait polls,
  first after 50 ms and at most once a second, and once more when the time runs out. A read without an answer
  by then has one more second, so a node that hangs holds the call a second longer. A node that cannot be reached is
  asked again until the time runs out, and the text then holds the last error.
- **A run that is gone.** A run that was never started, was deleted or [removed itself](#removing-ended-runs) is
  `NoSuchInstance`, at once.
- **Tokens.** Over HTTP a [`worker` token](app.md#authentication) is enough when the server has the [routes of flow
  runs](http.md#flow-runs-over-http), which the handle then reads. Without them `status`, `result` and `retry` read the
  actor, which needs the scope `read`: with a `worker` token alone they are `Fatal` with the server's `403`, while
  `start`, `signal` and `cancel` work.

**From the command line.** With the same routes on the server, an operator starts a run and waits for its output:

```sh
myapp run onboarding/user-42 --input '"ann@example.test"' --wait=5m
```

```text
run onboarding/user-42 started
"workspace-7"
```

`--wait` is 30 seconds without a time. A run that fails, is cancelled or has not ended in time makes the command exit
with 1. The [other commands](app.md#flow-runs-on-the-command-line) read, signal, cancel and retry a run. A caller in
another language uses [the routes](http.md#flow-runs-over-http) themselves.

**Test a flow.** In a `#[tokio::test(start_paused = true)]`, drive the turns before you ask for the result, as
[`TestActors`](core.md#testing-with-testactors) runs none by itself:

<!-- doctest
# use std::time::Duration;
# use cicada::prelude::*;
# use cicada::actors::{Flow, Step};
# struct Welcome;
# impl Flow for Welcome {
#     const TYPE: &'static str = "welcome";
#     type Input = String;
#     type Output = String;
#     async fn run(&self, step: &mut Step, user: String) -> Result<String, HandlerError> {
#         step.run("mail", |_key| async move { Ok::<_, HandlerError>(format!("mail-{user}")) }).await
#     }
# }
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@8
# Ok(())
# }
-->
```rust
use cicada::actors::{FlowActor, FlowOutcome, FlowRun};
use cicada::test::TestActors;

let test = TestActors::builder().with(|node| node.host(FlowActor::new(Welcome))).build().await?;
let run = FlowRun::<Welcome>::named("u1").start(test.system(), "ann".to_owned()).await?;
test.run_until_idle().await;
let outcome = run.result(Duration::from_secs(1)).await?;
assert!(matches!(outcome, FlowOutcome::FlowDone { output, .. } if output == "mail-ann"));
```

For a flow that sleeps, or a step that is tried again, move the time instead: `test.advance_time_by(duration).await`
runs everything that comes due on the way.

### When a step fails

A step that returns an error is tried again with the flow's retry policy, `Flow::retry()`, seven attempts by default, or
with [a policy of its own](#a-retry-policy-for-one-step). Each step starts its count from zero. A
`HandlerError::permanent` is not tried again. After that, `step.run` returns the error to your code. Handle it, and the
flow goes on:

<!-- doctest
# use cicada::prelude::*;
# use cicada::actors::Step;
# async fn charge(_order: &str, _key: &str) -> Result<String, HandlerError> { Ok("receipt-1".to_owned()) }
# async fn ship(_receipt: &str, _key: &str) -> HandlerResult { Ok(()) }
# async fn notify(_why: &str, _key: &str) -> HandlerResult { Ok(()) }
# async fn run(step: &mut Step, order: &str) -> HandlerResult {
@@9
# }
-->
```rust
// `charge` returns `HandlerError::permanent("card declined")` for a declined card.
match step.run("charge", |key| async move { charge(order, &key).await }).await {
    Ok(receipt) => step.run("ship", |key| async move { ship(&receipt, &key).await }).await,
    Err(e) if e.is_permanent() => {
        let why = e.to_string(); // "card declined"
        step.run("notify-declined", |key| async move { notify(&why, &key).await }).await
    }
    Err(e) => Err(e), // the service is still down after the last attempt: the run fails
}
```

The error is saved in the journal, so a replay gets the same error, takes the same branch and does not call `charge`
again ([ADR 0113](../adr/0113-flows-caught-errors-signals-parallel-steps-step-retry-and-run-retry.md)). Only its text,
cut at 1,000 characters, and `is_permanent()` are saved, not its type.

**A failed step may still have acted.** A charge that timed out may have gone through. Before you do something else
instead, look the charge up, or undo it with a call that accepts the same idempotency key.

**Passing the error on ends the run at once**, with `?`, with a text in front of it, or as the `source` of an error type
of your own:

<!-- doctest
# use cicada::prelude::*;
# use cicada::actors::Step;
# async fn charge(_order: &str, _key: &str) -> Result<String, std::io::Error> { Ok("receipt-1".to_owned()) }
# async fn run(step: &mut Step, order: String) -> HandlerResult {
# let order = order.as_str();
@@2
# let _ = receipt;
# Ok(()) }
-->
```rust
let charged = step.run("charge", |key| async move { charge(order, &key).await }).await;
let receipt: String = charged.map_err(|e| e.context(format!("charging order {order}")))?;
```

The run then fails with `charging order 7: card declined`: the context keeps the error, its causes and whether it is
permanent. An error made from its text alone, such as `HandlerError::msg(format!("charge: {e}"))`, is a new error of the
flow's code: the turn is tried again with the flow's retry policy before the run fails. Use
`HandlerError::permanent(format!("charge: {e}"))` to end the run at once with a text of your own.

`step.run` returns an error only for a step that failed for good. The other helpers, such as `step.sleep` and
`step.wait`, give your code no error to handle; pass theirs on with `?`. `step.take_place` is the exception: for needs
out of bounds it returns a permanent error, before it asks for anything. A step in a cleanup follows the same rules.

### A retry policy for one step

A charge that may be tried twice and a webhook that may be tried for an hour need different policies. Give one step its
own with `run_with`:

<!-- doctest
# use cicada::prelude::*;
# use cicada::actors::{Step, StepOptions};
# use std::time::Duration;
# async fn notify(_key: String) -> Result<(), std::io::Error> { Ok(()) }
# async fn run(step: &mut Step) -> HandlerResult {
@@2
# Ok(()) }
-->
```rust
let hook = StepOptions::new().retry(RetryPolicy::fixed(3, Duration::from_secs(5)));
step.run_with("webhook", hook, |key| notify(key)).await?;
```

The closure is called at most three times, five seconds apart, and then `run_with` returns the last error. All other
steps follow `Flow::retry()`. `RetryPolicy::exponential(attempts, first, max)` doubles the pause each time, and
`RetryPolicy::none()` tries once. `step.all_with` and `step.both_with` give a policy to [calls side by
side](#calls-side-by-side): each call has all its attempts. [flow_onboarding.rs](../../examples/src/flow_onboarding.rs)
tries its welcome mail for longer than its other steps.

- **Who is told.** The log has one warning per failed attempt, with the step, the pause and the reason. The state counts
  the attempts in `tries`.
- **`none()` is not "at most once".** The policy counts errors that the closure returns. After a panic, a turn past its
  maximum duration or a node that stopped, the step runs again, and only its key keeps the call from acting twice. A
  panic and a turn past its maximum count as attempts. One exception: a closure that blocks its thread past the maximum
  and then returns is not tried again, and the run stays `running` with nothing armed; run blocking code in
  `tokio::task::spawn_blocking`.
- **The code decides at each attempt.** The run does not save the policy, so a deploy changes it for running runs too. A
  public `Continue` tries at once and starts the count again.

### Calls side by side

`step.all(id, calls)` runs up to 100 calls at the same time, in one turn, and returns their values in the order of the
list. `step.both(id, first, second)` does it for two calls of different types:

<!-- doctest
# use cicada::prelude::*;
# use cicada::actors::Step;
# async fn fetch(_url: String, _key: String) -> Result<String, HandlerError> { Ok("page".to_owned()) }
# async fn load_user(_id: u32, _key: String) -> Result<String, HandlerError> { Ok("Ann".to_owned()) }
# async fn count_orders(_id: u32, _key: String) -> Result<usize, HandlerError> { Ok(2) }
# async fn run(step: &mut Step, urls: Vec<String>, id: u32) -> HandlerResult {
@@4
# let _ = (pages, user, orders);
# Ok(()) }
-->
```rust
let calls = urls.iter().map(|url| move |key: String| fetch(url.clone(), key));
let pages: Vec<String> = step.all("fetch", calls).await?;

let (user, orders) = step.both("load", |key| load_user(id, key), |key| count_orders(id, key)).await?;
```

**A node that stops while one of the calls runs saves none of them.** The turn commits once, when all have ended, so the
next turn makes every call again, with the same keys:

- **A call that must not act twice needs its key.** Pass the key on to the service, as with `step.run`.
- **A call too costly to repeat goes into a flow of its own.** Start each with
  [`step.request_flow`](#waiting-for-another-run) and join them with
  [`step.wait_all`](#joins-waiting-for-several-replies): each saves its own end.

Each call is a step of its own: call `i` has the id `fetch:i`, so its key ends in `/fetch:i`, and
`cleanup.main_result("fetch:0")` finds its result. The id you give has at most 97 characters.

**A call that fails does not stop the others.** The turn waits for all of them. Each call has the attempts of
`Flow::retry()`, or of the policy given to `all_with`, for itself. A panic is different: it fails the turn at once,
drops the calls that still run and saves nothing, so the next try of the turn makes every call again that no earlier
turn saved.

| What happened in the turn | What follows |
| --- | --- |
| Every call succeeded | All results are saved, and the flow goes on |
| A call failed for good: a permanent error, or its last attempt | The step is over. The results and that error are saved, no call is tried again, and `step.all` returns the error of the first call in the list that failed for good: [handle it](#when-a-step-fails) or pass it on |
| Some succeeded, the others failed with an attempt left | The results are saved. After the policy's pause, only the others are called again |
| All failed with an attempt left | No result is saved. After the policy's pause, all are called again |

To get the outcome of every call, let the closure return `Ok` of a `Result<T, String>`.

- **Put a timeout inside each closure.** The turn's [maximum duration](core.md#configuration), 15 minutes by default,
  covers all calls together, and a turn over it saves nothing. A call that times out by itself is only a failed call.
- **Keep the order of the list the same on every replay.** Build it from a `Vec` or a `BTreeMap`, never from a
  `HashMap`: a result belongs to a place in the list.
- **Split a long list**, also to run fewer calls at once: `urls.chunks(10).enumerate()`, with an id per part such as
  `format!("fetch-{i}")`. More than 100 calls in one step fail the turn for good before any of them runs.
- **Do not block the thread.** The calls share one task: use async clients, or `tokio::task::spawn_blocking`.

### Durable sleep

`step.sleep(id, duration)` saves a store-time deadline and schedules Continue without retaining a running handler.
Replay uses the saved time, even if the code’s duration changes. Early pokes/deliver-now cannot pass the sleep;
late wakes proceed immediately. Zero sleep still creates a commit boundary.

A lost timer is recovered with public Continue; deletion removes the run and timer. Deploy sleep-capable code to every
host before starting sleeping runs. Sleep ids share the step namespace/1000-entry limit; durations are bounded by
`MAX_DELAY` and year 9999. Timer continuations start linked traces with [OpenTelemetry](core.md#opentelemetry).

### Find or create in another system

A step that finds or creates something in another system, such as a note on a merge request found by a marker, must
take care when it runs again: the other system may hold the first create while its list does not show it yet.
`step.may_have_run()` says when that can be ([ADR 0092](../adr/0092-a-flow-step-knows-it-may-have-run.md)).
Look the thing up by a marker of the run. Each round is a step with its own id, and every round follows one rule:
read `may_have_run()` before the step; when it is true and nothing is found, save "unsure", sleep the call's request
timeout plus the other system's list delay, and start the next round. So only a step that runs with `may_have_run()`
false creates: the first execution of the first round, or of a round after a settle sleep. After a few rounds, fail
the run and let a person look:

<!-- doctest
# use cicada::prelude::*;
# use cicada::actors::Step;
# use serde::{Deserialize, Serialize};
# async fn find_note(_marker: &str) -> Result<Option<String>, HandlerError> { Ok(None) }
# async fn create_note(_marker: &str) -> Result<String, HandlerError> { Ok("note-1".to_owned()) }
@@12
# async fn run(step: &mut Step) -> Result<String, HandlerError> {
@@19
# }
-->
```rust
use std::time::Duration;

/// What one round found.
#[derive(Serialize, Deserialize)]
enum Found {
    Note(String),
    Unsure, // nothing listed, and an earlier create may be on its way
}

const SETTLE: Duration = Duration::from_secs(40); // the call's timeout (30 s) plus the list's delay (10 s)
const ROUNDS: u32 = 3;

let marker = format!("{}/note", step.address()); // one marker for every round
for round in 1..=ROUNDS {
    let unsure = step.may_have_run(); // read before the step: its closure cannot reach the Step
    let marker = marker.clone();
    let found: Found = step.run(&format!("note-{round}"), |_key| async move {
        if let Some(note) = find_note(&marker).await? {
            return Ok(Found::Note(note));
        }
        if unsure {
            return Ok(Found::Unsure); // never create after a possible create without a settle wait
        }
        Ok::<_, HandlerError>(Found::Note(create_note(&marker).await?))
    }).await?;
    match found {
        Found::Note(note) => return Ok(note),
        Found::Unsure => step.sleep(&format!("settle-{round}"), SETTLE).await?,
    }
}
Err(HandlerError::permanent(format!("note: still unsure after {ROUNDS} rounds; check the other system")))
```

**The result.** Within one life of a run, no create follows a possible earlier create without a settle wait. A round
whose step may have run before never creates; a step cut off after its create is retried with `may_have_run()` true,
finds nothing yet, saves "unsure" and leads to a settle sleep. This holds as long as the settle time covers the call's
timeout plus the list delay. A run still unsure after the last round fails for good with that reason, after its
cleanup ([how a run ends](#how-a-run-ends)).

- **Sleep in the flow, not in the closure.** A sleep inside the closure counts against the turn's lease and its
  [maximum duration](core.md#configuration); `step.sleep` is durable and holds no turn.
- **Never branch on it.** Branch on the saved result, as above, never on `may_have_run()` itself: as with
  `replaying()`, a helper called on one side only makes the next replay miss the journal, and the run fails for good.
- **When it is true.** On every new claim of the same `Continue`, whatever made the step run again (an error, a panic,
  a turn cut off at its maximum duration, a lost claim, a lease given back), and after a re-arm that replaced an armed
  `Continue`: a public `Continue` or `Start`, an operator retry or a dead-letter redrive. A host that pokes its running
  runs at every boot thus marks each run's next new step. It is also true after a turn that saved a part of a
  [parallel step](#calls-side-by-side): the calls that are left ran in that turn and failed. After any other progress
  it is false on the first claim of the new `Continue`. A `true` when nothing ran costs only the slower path.
- **What it cannot see.** A new life of a run, deleted and created again as a supervisor restart does (an empty journal
  and the same keys), and a run created with saved progress, unless that state sets `"rerun": true`.
- **Still at least once.** Each round's step runs at least once ([G4](../guarantees.md)): it may search again, but
  never creates again after a possible create without a settle wait. The steps and sleeps of all rounds count toward
  the 1,000 entries of a journal.

### Sending to actors

`step.send(id, to, message)` commits an optional target create, one message, its journal entry and the next Continue
together. Use `&actor` for an existing target, `Target::create(&actor, &state)` for an independent actor, or
`Target::child(&actor, &state)` for a child removed when the run is deleted. Existing actors keep their state.

This sends a report using the types from [sync.rs](../../examples/src/sync.rs):

<!-- doctest
# use cicada::HandlerResult;
# use cicada::actors::{Step, Target};
# use cicada_examples::sync::{Reports, ReportsMsg, ReportsState};
# async fn report(step: &mut Step) -> HandlerResult {
@@6
# Ok(()) }
-->
```rust
let reports = Reports { tenant: "acme".into() };
step.send(
    "report",
    Target::create(&reports, &ReportsState::default()),
    ReportsMsg::SyncFinished { imported: 25 },
).await?;
```

The entry saves the destination, generated message id and create kind, not the payload or initial state. Replay
matches only entry id and kind; it converts/serializes none of the proposed arguments, even if the target changed.
Argument construction still runs, so keep it deterministic and free of effects.

Chain `.pinned_to(node)` after `Target::create` or `Target::child` to create the target
[pinned](core.md#pin-an-actor-to-an-executor) to a node: only the node or worker with that id runs its turns. The same
works for `step.request` and `step.request_flow`. A run that got a node from a [placement pool](#placement-pool) pins
its children there, as in the rustdoc of `Target::pinned_to`:

<!-- doctest
# use cicada::prelude::*;
# use cicada::store::NodeId;
# use cicada::actors::{Step, Target};
# use serde::{Deserialize, Serialize};
# #[derive(Clone, Serialize, Deserialize)]
# struct Job(String);
# impl ActorRef for Job { const TYPE: &'static str = "jobs"; type Message = JobMsg; }
# #[derive(Serialize, Deserialize, JsonSchema)]
# #[serde(tag = "type")]
# enum JobMsg { Start }
# struct Placed { job: String, node: String }
# async fn start(step: &mut Step, placed: Placed) -> HandlerResult {
@@3
# Ok(()) }
-->
```rust
let node = NodeId::new(placed.node).map_err(HandlerError::permanent)?;
let job = Job(placed.job);
step.send("start", Target::child(&job, &NoState {}).pinned_to(node), JobMsg::Start).await?;
```

- The pin is fixed at the create: an actor that exists keeps its own pin, or none. A pin on a target the send does not
  create, such as `Target::existing(&actor).pinned_to(node)`, fails the turn permanently.
- Like the initial state, the pin is not saved in the journal: replay creates nothing and does not check it, so a pin
  added later to a saved send is neither used nor refused.
- A pin over 200 characters or with a NUL fails the turn permanently, also when the target exists.
- A pin has no failover: if its node never polls, the actor's messages wait.

Chain `.label(name, value)` after `Target::create` or `Target::child`, once per label, to create the
target with [labels](core.md#label-an-actor), such as `Target::child(&job, &NoState {}).label("finding", id)`. A child
also has the run's labels, its own value winning. Labels follow the rules of the pin above: they are fixed at the
create, a label on a target the send does not create fails the turn permanently, labels beyond their bounds fail it
permanently at the commit, also when the target exists, and the journal does not save them, so replay creates nothing
and checks nothing.

Enqueueing is not target success. The message is due now, uses the executing Continue's correlation id and has **no
retry policy** of its own, so that of the [target's type](core.md#retry) counts; only the steps that take and give back
a permit or a place set one. Target failure leaves flow progress intact; design business-failure reporting and recovery
explicitly.

| Problem | Outcome |
| --- | --- |
| Self-target, conversion/encoding error, a caught conversion panic, or a pin or label on a target the send does not create | Permanently refused |
| Unregistered type, unsupported message, initial state that is null, contains NUL or exceeds depth limits, a pin over 200 characters or with a NUL, or a label beyond its bounds—even for an existing target | Permanently refused by raw-operation checks |
| Registry read fails | Cause `node`; retried by the flow's policy |
| Missing target of a type without [`create_on_send`](core.md#create-an-actor), or child create collides with an actor having another parent or none | Commit rejected, cause `commit`; fix the target and send a public Continue |

A failed turn commits no create, message or entry. After a rejected commit, public Continue attempts the send afresh
with a new message id. [Flow tests](../../crates/cicada-actors/tests/flow.rs) cover atomicity, replay and recovery.

### Requests and reply waits

`step.request(id, to, build)` sends work carrying a typed `ReplyTo<T>` route; `step.wait(id, &request)` returns its
reply as `T`. Use `step.wait_timeout` to branch on a reply or timeout. Targets use the same existing/create/child
choices as `step.send`. A container actor is such a target: request it with `ContainerMsg::StartWithReply` and wait for
its `ContainerEnd` ([a flow as the caller](containers.md#host-and-start)). This purchase sets a one-week decision
deadline, from [flow_approval.rs](../../examples/src/flow_approval.rs):

<!-- doctest
# use cicada::HandlerResult;
# use cicada::actors::{Step, Target, Waited};
# use cicada_examples::flow_approval::{Approvals, ApprovalsMsg, ApprovalsState, DECISION_TIMEOUT, Decision, PurchaseInput};
# async fn ask(step: &mut Step, input: PurchaseInput) -> HandlerResult {
# let approvals = Approvals { team: input.team.clone() };
# let empty = ApprovalsState::default();
@@6
# let _: Option<Decision> = decision;
# Ok(()) }
-->
```rust
let ask = |reply| ApprovalsMsg::Ask { item: input.item.clone(), cents: input.cents, reply };
let request = step.request("ask-approval", Target::create(&approvals, &empty), ask).await?;
let decision: Option<Decision> = match step.wait_timeout("decision", &request, DECISION_TIMEOUT).await? {
    Waited::Received(decision) => Some(decision),
    Waited::TimedOut => None,
};
```

The target stores the route until it can reply from one of its own turns:

<!-- doctest
# use cicada::{HandlerResult, Turn};
# use cicada_examples::flow_approval::{ApprovalsActor, Decision, Pending};
# async fn decide(turn: &mut Turn<ApprovalsActor>, decided: Pending, approved: bool, by: String) -> HandlerResult {
@@1
# Ok(()) }
-->
```rust
decided.reply.send(turn, &Decision { approved, by }).await?;
```

The route is `{run, request}`: run address and request message id, with the same wire form for every `T`.
The request/create/entry/Continue commit together; replay returns the saved request without calling its builder.
The reply commits with the target's turn, is due now, carries that turn's correlation id and has no retry policy of
its own. `reply.send` rejects encoding errors, NUL and values deeper than 61 levels with `TurnError::Invalid`.

For a port that serves actors as well as flows, declare `reply: ReplyRoute<T>` in its request. A flow's
request builder puts `r.into()` in that field, and `step.wait` returns `T`; an actor puts
`ReplyRoute::actor(turn.self_address().clone()).correlation(id)` there. The target replies to either with
`reply.send(turn, &value).await?`. The flow form carries `run` and `request`, the actor form `actor` and an optional
`correlation` string, which travels with a stored route into a later turn: set a distinct one when an actor must match
several open requests, or the reply inherits the replying turn's correlation id. The rustdoc of `ReplyRoute::send` shows
both callers and the target. The send checks the reply type name against the caller's registered contract and fails
with `TurnError::SendRejected` when it is missing; a reply value without a message type tag is `TurnError::Invalid`.

**Reply from a self-message when the caller may be gone.** A reply commits with the target's turn, and its recipient
must exist at commit, unless its type has [`create_on_send`](core.md#create-an-actor). When the caller may be gone by
then, deleted or a session that ended, a reply in the turn that does the work fails that whole turn with the cause
`commit`, and its work is lost with it. Save the result instead, send yourself a message that carries the route, and
reply from that message's turn:

<!-- doctest
# use cicada::prelude::*;
# use serde::{Deserialize, Serialize};
# #[derive(Clone, Serialize, Deserialize)]
# struct Task;
# impl ActorRef for Task { const TYPE: &'static str = "tasks"; type Message = TaskMsg; }
# #[derive(Serialize, Deserialize, JsonSchema)]
# #[serde(tag = "type")]
# enum TaskReply { Finished { size: u32 } }
# #[derive(Default, Serialize, Deserialize, JsonSchema)]
# struct TaskState { reply: Option<ReplyRoute<TaskReply>>, size: Option<u32> }
# struct TaskActor;
@@33
-->
```rust
use cicada::actors::ReplyRoute;

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum TaskMsg {
    Start { reply: ReplyRoute<TaskReply> },
    Done { size: u32 },
    SendReply { reply: ReplyRoute<TaskReply>, size: u32 },
}

impl Actor for TaskActor {
    type Ref = Task;
    type State = TaskState;

    async fn handle(&self, turn: &mut Turn<Self>, message: TaskMsg) -> HandlerResult {
        match message {
            // The request's turn saves the route.
            TaskMsg::Start { reply } => turn.state_mut().reply = Some(reply),
            // The working turn commits its result and replies one turn later.
            TaskMsg::Done { size } => {
                turn.state_mut().size = Some(size);
                if let Some(reply) = turn.state_mut().reply.take() {
                    turn.send_self(TaskMsg::SendReply { reply, size })?;
                }
            }
            // Only this turn fails when the caller is gone.
            TaskMsg::SendReply { reply, size } => {
                reply.send(turn, &TaskReply::Finished { size }).await?;
            }
        }
        Ok(())
    }
}
```

A missing caller then fails only `SendReply`, with the cause `commit`, which its outcome and the target's watchers
show; the work stays committed. The reply goes out one turn later. The failed message is tried once, since a rejected
commit is not tried again, so a caller that comes back later does not get that reply. Every send of a turn still
commits together or not at all. The permit pool's `Notify` works this way; the source is the test actor `TaskActor` in
[reply_route.rs](../../crates/cicada-actors/tests/reply_route.rs).

Neither wait keeps a handler open or polls. An untimed wait **parks** with `armed: null`; a timed wait saves a
deadline and arms one Continue due then. The deadline is the wait-creating turn's claim store time plus the timeout
(rounded up to microseconds), not the request time. Replay uses the saved deadline even if the timeout changes.
A timeout beyond `MAX_DELAY` or year 9999 is permanently refused, even when a reply arrived early.

The reply turn runs no flow code: it saves the value, closes the wait, cancels any deadline timer and arms Continue
with the reply's correlation id, atomically. With no kept reply, a Continue at or after the deadline commits
`TimedOut` and arms another Continue with its own correlation id. **Only the next execution returns the committed
outcome**. A new wait with zero timeout still commits open first unless an early reply is already kept.
Timeout is `Waited::TimedOut` data, not a retryable error.
See [the message diagram](patterns.md#flow-requests-and-replies).

Mailbox order `(deliverAt, seq)` decides the race. A reply handled first can win **after** the deadline; pausing,
outages or a slow commit can delay the decision. Once committed, the outcome survives later retries and ignores
late replies. A timeout neither stops the target's work nor cleans it up; send an application cancellation message
if needed.

Only the **first eligible reply from the saved target address** counts. Unknown, duplicate, closed or wrong-sender
replies write nothing. Direct HTTP sends have no sender; delegates and children have their own addresses. A retry or a
redrive of a failed reply has the target as its sender, so it counts. Delegates must return results through the target.
Trusted workers executing the target's leased turn send as that target. This checks actor addresses, not human identity;
control who can make the target reply.

| Situation | Recovery or limit |
| --- | --- |
| Target fails, disappears or never replies | Untimed wait stays parked; use a timed wait to give up, or reply with business failure data |
| Public Continue before deadline / while parked | Rearms the saved deadline / parks again; no new entry or request |
| Deadline Continue cancelled, purged or failed | Wait stays open, even past the deadline. Send public Continue to decide timeout; a reply handled first can still win |
| Saved reply does not decode as `T` | Permanently fails execution; fix code and poke with Continue. The saved outcome stays |
| Run deleted before target replies | The target's whole commit is rejected |
| Run paused / continuation lost after closure | Resume to handle replies / send public Continue to replay the saved outcome |

Keep each running wait's helper stable: switching between `wait` and `wait_timeout` permanently fails replay.

### Signals: waiting for a person

A flow can wait for something that nobody was asked for in a message: an approval in a web form, a webhook, a command
of an operator. `step.signal(name)` waits for the signal of that name, and `step.signal_timeout` gives up at a deadline.
This purchase waits for an approval, for at most a week:

<!-- doctest
# use std::time::Duration;
# use cicada::prelude::*;
# use cicada::test::TestActors;
# async fn place_order(item: String, _key: String) -> Result<String, HandlerError> { Ok(format!("ordered {item}")) }
@@24
#
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let test = TestActors::builder().with(|node| node.host(cicada::actors::FlowActor::new(Purchase))).build().await?;
# let run = cicada::actors::FlowRun::<Purchase>::named("p1").start(test.system(), "a chair".into()).await?;
# test.run_until_idle().await;
# run.signal("approval", &Approval { ok: true, by: "ann".into() }).await?;
# test.run_until_idle().await;
# let outcome = run.result(Duration::from_secs(1)).await?;
# assert!(matches!(outcome, cicada::actors::FlowOutcome::FlowDone { output, .. } if output == "ordered a chair"));
# Ok(()) }
-->
```rust
use cicada::actors::{Flow, Step, Waited};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Approval {
    ok: bool,
    by: String,
}

struct Purchase;

impl Flow for Purchase {
    const TYPE: &'static str = "purchase";
    type Input = String;
    type Output = String;

    async fn run(&self, step: &mut Step, item: String) -> Result<String, HandlerError> {
        match step.signal_timeout::<Approval>("approval", Duration::from_secs(7 * 86_400)).await? {
            Waited::Received(approval) if approval.ok => step.run("order", |key| place_order(item, key)).await,
            Waited::Received(approval) => Ok(format!("rejected by {}", approval.by)),
            Waited::TimedOut => Ok("expired".to_owned()),
        }
    }
}
```

Whoever knows the run's key answers it, with a node or an `ActorClient`:

<!-- doctest
# use cicada::actors::{Flow, FlowRun, Step};
# use cicada::client::ActorClient;
# struct Purchase;
# impl Flow for Purchase {
#     const TYPE: &'static str = "purchase";
#     type Input = String;
#     type Output = String;
#     async fn run(&self, _step: &mut Step, item: String) -> Result<String, cicada::HandlerError> { Ok(item) }
# }
# #[derive(serde::Serialize)]
# struct Approval { ok: bool, by: String }
# async fn approve(client: &ActorClient) -> Result<(), cicada::ActorApiError> {
@@2
# let _ = message;
# Ok(()) }
-->
```rust,no_run
let run = FlowRun::<Purchase>::named("p1").handle(client);
let message = run.signal("approval", &Approval { ok: true, by: "ann".into() }).await?;
```

or from the command line:

```sh
cicada send purchase/p1 --type Signal --payload '{"name":"approval","value":{"ok":true,"by":"ann"}}' --wait
```

An actor sends one from its turn with `turn.send(&run, FlowMsg::signal("approval", &approval)?)?`.

- **A signal may come early.** The run must exist, but it need not wait yet. It keeps the signal, and the wait for that
  name then returns at once.
- **One signal per wait.** Two signals of one name go to two waits, in the order they came. Wait for the same name as
  often as you like, in a loop too. The name may not be the id of a step.
- **The value is saved** with the wait, so a replay on any node gives the same one.
- **A deadline.** The run takes a signal that it keeps, also when the deadline has passed. One that comes after the
  wait gave up stays for the next wait of that name.
- **Try again safely.** Each call of `run.signal` is a new signal. A webhook that may be delivered twice sends
  `FlowMsg::signal(…)` with an id of its own: `api.send_with(run.run(), signal, SendOptions::new().id(id))`. The store
  takes one message per id, [as for any message](core.md#message-persistence).

**The run waits on although you sent the signal?** Look at the open wait, the last entry of the `journal` in
`cicada get actor purchase/p1 -o json`. A value that does not fit the type in the flow is dropped, so that a typing
error does not end the run, and `dropped` says why. Send the right one:

```json
{"kind": "signal", "id": "approval", "until": "2026-12-31T10:00:00Z", "outcome": null,
 "dropped": "the signal does not decode as the type the flow asks for: missing field `by`",
 "at": "2026-12-24T10:00:00Z"}
```

`FlowState::open_wait()` gives the same entry in Rust. A signal under another name than the flow waits for is in
`signals` of the same state. The node that ran the flow also logs a warning for each signal it drops.

`run.signal` returns once the message is queued. The message fails, with the reason in its
[outcome](core.md#message-persistence), when the run cannot keep the signal. The run itself does not change:

| Refused | Limit |
| --- | --- |
| The run has ended | A done, cancelled or failed run takes no signals |
| Too many signals that no wait has taken | 100, and 1 MiB of JSON together |
| The value is too large or too deep | 64 KiB of JSON and 61 levels; `run.signal` says so before it sends |

Signals that nobody took stay in the state of the ended run and go with it. A [cleanup](#cleaning-up-after-a-cancel)
may wait for signals too, and takes those that the main code left. The list of runs shows the name of the signal that a
run waits for in [`waiting`](#list-the-runs), which makes it a list of what waits for a person.

To ask an actor and wait for its answer, use a [request](#requests-and-reply-waits): the run then takes the answer of
that actor only, while anyone who may send to a run can signal it.

### Joins: waiting for several replies

Start independent jobs with `step.request`, then join their replies with one wait entry. Choose the result you need:

| Helper | Returns |
| --- | --- |
| `step.wait_all(id, &requests)` | `Vec<T>` in request-list order, after every reply |
| `step.wait_all_timeout(id, &requests, timeout)` | `Vec<Waited<T>>` in request-list order; missing replies become `TimedOut` when the timeout decision commits |
| `step.wait_first(id, &requests)` | `(index, value)` for the listed request whose reply the run **accepted first** |
| `step.wait_first_timeout(id, &requests, timeout)` | `Waited::Received((index, value))`, or `Waited::TimedOut` with no winner |

The sign-off in [flow_approval.rs](../../examples/src/flow_approval.rs) asks every team and sets a one-week deadline:

<!-- doctest
# use cicada::HandlerResult;
# use cicada::actors::{Step, Target, Waited};
# use cicada_examples::flow_approval::{Approvals, ApprovalsMsg, ApprovalsState, DECISION_TIMEOUT, Decision, SignOffInput};
# async fn sign_off(step: &mut Step, input: SignOffInput) -> HandlerResult {
# let empty = ApprovalsState::default();
@@8
# let _: Vec<Waited<Decision>> = slots;
# Ok(()) }
-->
```rust
let mut requests = Vec::new();
for team in &input.teams {
    let approvals = Approvals { team: team.clone() };
    let ask = |reply| ApprovalsMsg::Ask { item: input.item.clone(), cents: input.cents, reply };
    requests.push(step.request(&format!("ask-{team}"), Target::create(&approvals, &empty), ask).await?);
}
// One slot per team, in the order of `input.teams`.
let slots = step.wait_all_timeout("sign-offs", &requests, DECISION_TIMEOUT).await?;
```

A timed-out all join keeps partial results: each slot is `Received(reply)` or `TimedOut`. It times out when the
decision commits at or after the deadline, with the replies kept then; the [single-wait ordering rules](#requests-and-reply-waits)
apply. The same example's quote buys from the first supplier to offer:

<!-- doctest
# use cicada::HandlerResult;
# use cicada::actors::{Request, Step};
# use cicada_examples::flow_approval::{Offer, QuoteInput};
# async fn first(step: &mut Step, input: QuoteInput, quotes: Vec<Request<Offer>>) -> HandlerResult {
@@2
# let _: (&str, Offer) = (supplier, offer);
# Ok(()) }
-->
```rust
let (winner, offer) = step.wait_first("first-quote", &quotes).await?;
let supplier = input.suppliers[winner].as_str();
```

Build the borrowed slice (`Vec` or array) deterministically from input and earlier results; replay compares its exact
order and mode. All handles share one reply type `T`; use an enum for several shapes. A join takes 1–100 distinct
earlier requests that no other wait names. With 100 requests, their join uses 101 of the 1000 journal entries.

Replies are kept as accepted, even before the join exists. A partial reply leaves the run parked or its deadline
Continue unchanged. Only the completing reply closes the join, cancels any timer and arms Continue with its correlation
id; no reply turn runs flow code. The next execution returns the saved selection and decodes only those replies.
For a first join, **acceptance order decides the winner**, including early replies. Preserve the `replies` order when
restoring progress. Once committed, every slot and winner stays stable on replay.

Closing a join closes **all** its requests. Losing or late targets keep working; their later replies are ignored without
a write. Cleanup needs new requests, since no later wait can reuse any of the closed join's handles.

| Situation | Recovery or limit |
| --- | --- |
| Empty list, more than 100 handles, duplicates, unknown or already-used requests | Permanently fails execution before checking kept replies |
| Changed list/order, all versus first, or deadline presence | Permanently fails replay; change joins only for new runs or drain old ones |
| Selected reply does not decode as `T` | Permanent failure names its position; fix code and send public Continue. The saved outcome stays |

A one-request all join replays the matching single wait; a first join stays distinct even with one request.

### Waiting for another run

A reusable flow can be started and awaited by flows and by actors
([ADR 0081](../adr/0081-a-flow-run-as-the-target-of-a-request.md)). From a flow, call
`step.request_flow::<F>(id, Target::child(&run, &FlowState::new(input)))` and wait for the returned request like any
other: the wait returns a `FlowOutcome<F::Output>`, matched as `FlowDone { output, .. }`, `FlowCancelled { .. }` or
`FlowFailed { reason, .. }`. The child run and its `Start` commit with the request entry, and deleting the caller deletes
the child; the target's type pins the output, so `FlowState::new` needs no `<_>` here. The rustdoc of
`Step::request_flow` shows a flow caller.

From an actor, `run.start_child_in(turn, input)?` creates the run as the actor's child and starts it with
the actor as its route, both committed with the actor's turn. The actor's message family holds the three outcome
variants with the same names and fields, checked when the outcome is sent. The outcome carries no correlation id: tell
runs apart with `outcome.run()`, the run's address in every variant. These arms of an actor's `handle` start a run
and record its output:

<!-- doctest
# use cicada::prelude::*;
# use cicada::actors::{Flow, FlowRun, Step};
# use serde::{Deserialize, Serialize};
# struct Verify;
# impl Flow for Verify {
#     const TYPE: &'static str = "verify";
#     type Input = String;
#     type Output = u32;
#     async fn run(&self, step: &mut Step, build: String) -> Result<u32, HandlerError> {
#         step.run("check", |_key| async move { Ok::<_, HandlerError>(build.len() as u32) }).await
#     }
# }
# #[derive(Clone, Serialize, Deserialize)]
# struct Ticket(String);
# impl ActorRef for Ticket {
#     const TYPE: &'static str = "tickets";
#     type Message = TicketMsg;
# }
# #[derive(Serialize, Deserialize, JsonSchema)]
# #[serde(tag = "type")]
# enum TicketMsg {
#     Verify { build: String },
#     FlowDone { run: ActorAddress, output: u32 },
#     FlowCancelled { run: ActorAddress },
#     FlowFailed { run: ActorAddress, reason: String },
# }
# #[derive(Default, Serialize, Deserialize, JsonSchema)]
# struct Checks { passed: Vec<(String, u32)> }
# struct TicketActor;
# impl Actor for TicketActor {
#     type Ref = Ticket;
#     type State = Checks;
#     async fn handle(&self, turn: &mut Turn<Self>, message: TicketMsg) -> HandlerResult {
#         match message {
@@4
#             TicketMsg::FlowCancelled { .. } | TicketMsg::FlowFailed { .. } => {}
#         }
#         Ok(())
#     }
# }
-->
```rust
TicketMsg::Verify { build } => {
    FlowRun::<Verify>::named(build.clone()).start_child_in(turn, build)?;
}
TicketMsg::FlowDone { run, output } => turn.state_mut().passed.push((run.to_string(), output)),
```

Repeating is safe: the child keeps its state, and the same route only restarts it. A run that exists with another
parent, or none, rejects the actor's commit. For a correlation id, or a run that is not a child, create the run
yourself and send `FlowMsg::start(ReplyRoute::actor(turn.self_address().clone()).correlation(id))` in the same turn;
the outcome then carries the route's correlation id. `CallerActor` in
[flow_request.rs](../../crates/cicada-actors/tests/flow_request.rs) is a tested actor caller of both kinds.

- A run has one caller: a second `Start` with another route fails for good. Start one run per caller.
- A failed run that somebody [retries](#retry-a-failed-run) sends its outcome again at its new end: an actor gets both,
  a flow keeps the first.
- The outcome is sent after the end, in a turn of its own. If the caller is gone, only that outcome message fails;
  a public `Continue` to the run sends it again.
- A run started by a plain `Continue` sends no outcome; a late `Start` to an ended run without a route gets the
  outcome at once.
- The outcome wraps the output, which must stay at most 60 levels deep.

### How a run ends

A run's `status` is `running`, `cancelling`, `done`, `cancelled` or `failed`:

| Status | Meaning |
| --- | --- |
| `done` | `run` returned its output; `output` holds it (`null` for `()`) |
| `cancelled` | A `Cancel` reached the running run, and its cleanup succeeded |
| `failed` | The main code failed for good and the cleanup then succeeded, or the cleanup itself failed for good. `failure` holds the reason: the main code's error text, `cleanup: <error>`, or both joined by `; `, with NUL replaced by U+FFFD and cut at 1,000 characters |
| `cancelling` with a `failure` | The main code failed and the cleanup has not finished yet |

The turn that ends the main code succeeds, so its message ends done; with the default `on_cancel` the run is `failed`
one turn later. So a failed main code still frees what the run holds, through `on_cancel`. A run whose flow code fails
on every attempt does not notify watchers and leaves no dead letter: read its status and reason. The node logs a warning
with the run, the step and the reason. After a fix, [retry the run](#retry-a-failed-run).

`state.outcome(&run_address)` gives the `FlowOutcome` a reply route would get, borrowing the output:
`FlowDone`, `FlowCancelled` or `FlowFailed`, or `None` while the run is running or cancelling. Code that has read a
run's state uses it instead of matching on `status`, `output` and `failure`; code that waits for the end uses
[the handle](#start-a-run-and-await-its-result). Read the state as `FlowState<Input, Output>` to get a typed output.

An ended run's state holds `ended_at` (`endedAt` on the wire), the store time of the turn that ended it
([ADR 0106](../adr/0106-a-flow-run-records-its-end.md)): the turn that returned the output for `done`, and the
cleanup's last turn for `cancelled` and `failed`. It is saved once: a later `Continue`, a late reply, the turn that
sends the outcome to the caller and the removal leave it, so a list of runs shows each run's end from its state alone.
It is `None` while the run is running or cancelling, and on a run that ended before flows recorded it. It is not the
time the caller got the outcome, which goes in a later turn. The tests are `every_end_records_its_time_once` in
[flow_keep.rs](../../crates/cicada-actors/tests/flow_keep.rs).

An ended run keeps its state until it is deleted, or until its flow's keep passed
([removing ended runs](#removing-ended-runs)).

### Retry a failed run

A run failed because of a bug in a step, and you have deployed the fix. `run.retry()` runs it again from where it
failed. This run called `reserve` and `charge`, and failed at `ship`:

<!-- doctest
# use std::sync::Mutex;
# use std::sync::atomic::{AtomicBool, Ordering};
# use std::time::Duration;
# use cicada::prelude::*;
# use cicada::actors::{Flow, FlowActor, FlowOutcome, FlowRun, Step};
# use cicada::test::TestActors;
# static FIXED: AtomicBool = AtomicBool::new(false);
# static CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
# struct Order;
# impl Flow for Order {
#     const TYPE: &'static str = "order";
#     type Input = String;
#     type Output = ();
#     async fn run(&self, step: &mut Step, _order: String) -> HandlerResult {
#         for id in ["reserve", "charge", "ship"] {
#             step.run(id, |key| async move {
#                 CALLS.lock().unwrap().push(key);
#                 if id == "ship" && !FIXED.load(Ordering::SeqCst) {
#                     return Err(HandlerError::permanent("no address"));
#                 }
#                 Ok(())
#             }).await?;
#         }
#         Ok(())
#     }
# }
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let test = TestActors::builder().with(|node| node.host(FlowActor::new(Order))).build().await?;
# FlowRun::<Order>::named("o1").start(test.system(), "o1".to_owned()).await?;
# test.run_until_idle().await;
# FIXED.store(true, Ordering::SeqCst);
# let api = test.system();
@@2
# test.run_until_idle().await;
@@2
# assert_eq!(*CALLS.lock().unwrap(), ["order/o1/reserve", "order/o1/charge", "order/o1/ship", "order/o1/ship"]);
# Ok(())
# }
-->
```rust
let run = FlowRun::<Order>::named("o1").handle(api); // a node or an `ActorClient`
run.retry().await?; // queued
let outcome = run.result(Duration::from_secs(30)).await?; // the new end, never the old failure
assert!(matches!(outcome, FlowOutcome::FlowDone { .. }));
```

`reserve` and `charge` are not called again. `ship` is, with the same idempotency key and all its attempts. An actor
sends `FlowMsg::Retry` in its turn instead.

The log says which step failed for good, where the run failed, and where a retry goes on:

```text
WARN cicada_actors::flow: Step `ship` of order/o1 failed at attempt 1 for good: no address
WARN cicada_actors::flow: The flow run order/o1 failed at step `ship`: no address
INFO cicada_actors::flow: The flow run order/o1 goes on at step `ship`, retry 1
```

What ended the run decides where the retry goes on. `FlowState::failed_step` names the step, if there is one:

| What ended the run | The retry |
| --- | --- |
| The error of a step that your code passed on, with `?`, with a `context` or as a `source` | Calls that step again |
| Failed calls of [`step.all` or `step.both`](#calls-side-by-side) | Calls only those again and keeps the results of the others |
| An error of your own right after failed steps, such as `HandlerError::permanent(format!("charge: {e}"))` | Goes back to the first of those failed steps. Waits in between do not matter |
| The failure of [another run](#waiting-for-another-run) that your code waited for | Goes back to that wait, and [the other run goes on too](#retry-a-run-whose-child-failed) |
| Any other error of your code | Keeps all steps, also failed ones that you handled, and runs the code again. The log says `goes on after its last saved entry` |

The last row helps when your code was wrong. When it was not, the run ends the same way again: a flow that ran `refund`
after `ship` failed, and then returned `HandlerError::permanent(format!("not shipped: {e}"))`, calls no step in the
retry. Start a new run under another key then.

**Keep a flow open to a retry: after a failed step, save nothing.** Anything saved after it, such as a refund, may have
undone earlier steps. So a run that saved something and then passed the step's error on refuses a retry; only more
failed steps and waits may follow. A run whose cleanup saved something refuses it too: give the flow no
[`on_cancel`](#cleaning-up-after-a-cancel), or one that returns early when `cleanup.failure()` is `Some`. A failed run
that still had to [stop the work of a request](#stopping-the-work-of-a-request), such as a container, saved that in its
cleanup too. A flow that sends a notice about its own failure gives up the retry by it. Send that from the actor that
started the run, which gets the outcome, or from [the list of runs](#list-the-runs), which has the failed ones.

A retry is the wrong tool in these cases. Start a new run under another key:

- **The run refuses it.** It saved something after a failed step and then passed on that step's error, its cleanup saved
  something, or it was cancelled. `run.retry()` returns `ActorApiError::Invalid` with the reason and sends nothing. A
  run that is running, cancelling or done refuses a retry in the same way.
- **The input was wrong.** A retry keeps the input.
- **The fix changes what comes before the failed step.** The saved steps must replay as they are.
- **The service remembers the error under the idempotency key.** It then gives the same answer again.
- **A [container](containers.md) or another actor that it waited for failed.** That end is saved in this run's journal,
  so a retry ends the same way.

What else a retry does:

- **The caller hears twice.** An actor that started the run as its caller got `FlowFailed`, and gets the outcome of the
  retry as a second message. A flow that waited with `step.request_flow` keeps the failure it got, until you retry that
  flow.
- **Replies and signals stay**, also those that a wait after the failed step took: nobody sends an approval twice, and a
  permit is not taken twice. A wait that timed out gets its whole time again. A failed run that can be retried keeps the
  replies that come meanwhile. It refuses new signals: send them after the retry.
- **The time to its [removal](#removing-ended-runs) starts again** at the new end.
- **Another handle can still read the old failure** until the run has handled the retry. The handle that retried, and
  its clones, wait for the new end. `FlowState::retries` counts the retries.

The tests are in [flow_retry.rs](../../crates/cicada-actors/tests/flow_retry.rs).

### Retry a run whose child failed

A run waited for [another run](#waiting-for-another-run), its child, and failed because that failed. Retry the parent
only. This order called `charge` and started `ship/o1`, which called `pack` and failed at `label`:

<!-- doctest
# use std::sync::Mutex;
# use std::sync::atomic::{AtomicBool, Ordering};
# use std::time::Duration;
# use cicada::prelude::*;
# use cicada::actors::{Flow, FlowActor, FlowOutcome, FlowRun, Step, Target};
# use cicada::test::TestActors;
# static FIXED: AtomicBool = AtomicBool::new(false);
# static CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
# struct Ship;
# impl Flow for Ship {
#     const TYPE: &'static str = "ship";
#     type Input = String;
#     type Output = String;
#     async fn run(&self, step: &mut Step, _order: String) -> Result<String, HandlerError> {
#         for id in ["pack", "label"] {
#             step.run(id, |key| async move {
#                 CALLS.lock().unwrap().push(key);
#                 if id == "label" && !FIXED.load(Ordering::SeqCst) {
#                     return Err(HandlerError::permanent("no address"));
#                 }
#                 Ok(())
#             }).await?;
#         }
#         Ok("label-1".to_owned())
#     }
# }
# struct Order;
# impl Flow for Order {
#     const TYPE: &'static str = "order";
#     type Input = String;
#     type Output = String;
#     async fn run(&self, step: &mut Step, order: String) -> Result<String, HandlerError> {
#         step.run("charge", |key| async move { CALLS.lock().unwrap().push(key); Ok::<_, HandlerError>(()) }).await?;
@@7
#     }
# }
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let test = TestActors::builder()
#     .with(|node| node.host(FlowActor::new(Order)).host(FlowActor::new(Ship))).build().await?;
# let api = test.system();
# let run = FlowRun::<Order>::named("o1").start(api, "o1".to_owned()).await?;
# test.run_until_idle().await;
# let outcome = run.result(Duration::from_secs(30)).await?;
# assert!(matches!(outcome, FlowOutcome::FlowFailed { reason, .. } if reason == "not shipped: no address"));
# FIXED.store(true, Ordering::SeqCst);
@@4
# test.run_until_idle().await;
@@3
# assert_eq!(*CALLS.lock().unwrap(),
#     ["order/o1/charge", "ship/o1/pack", "ship/o1/label", "ship/o1/label"]);
# Ok(())
# }
-->
```rust
let ship = FlowRun::<Ship>::named(&order);
let request = step.request_flow::<Ship>("ship", Target::child(&ship, &FlowRun::<Ship>::initial(order))).await?;
match step.wait("shipped", &request).await? {
    FlowOutcome::FlowDone { output, .. } => Ok(output),
    FlowOutcome::FlowFailed { reason, .. } => Err(HandlerError::permanent(format!("not shipped: {reason}"))),
    FlowOutcome::FlowCancelled { .. } => Err(HandlerError::permanent("the shipping was cancelled")),
}

// After the fix, from your own code:
let run = FlowRun::<Order>::named("o1").handle(api);
run.retry().await?;

let outcome = run.result(Duration::from_secs(30)).await?;
assert!(matches!(outcome, FlowOutcome::FlowDone { output, .. } if output == "label-1"));
```

The retry calls only `label` again. The parent goes back to its wait, and the child goes on by the rules of
[a retry](#retry-a-failed-run). A child that failed because of a child of its own does the same, down the whole tree.

What the parent gets depends on the child:

| The child | The parent gets |
| --- | --- |
| Failed, and can be retried | The end of its retry |
| Was retried by hand meanwhile | Its new end, once there is one |
| Was cancelled meanwhile | `FlowCancelled` |
| Failed, and cannot be retried, such as after a cleanup that saved something | `FlowFailed`, whose reason names the child and says why. Pass `reason` on, as above, and the parent fails with it |
| Was deleted | The end of a new child, made from the same input. It starts at its first step with the same step keys, so **steps that had worked are called again** |

- **Several children:** only those that failed run again. The ends of the others stay.
- **Do nothing after the failed wait.** When your code ran a step or sent a message there, such as a notice, and then
  returned an error of its own, the retry keeps the failure and leaves the child alone.
- **A child that was cancelled is not a failed one.** The parent ends the same way again.

The tests are in [flow_retry_child.rs](../../crates/cicada-actors/tests/flow_retry_child.rs).

### Find a stuck run and move it on

A run can stop without an end. Its turn panicked or took too long, its code no longer fits its saved steps, or somebody
purged its mailbox. Such a run still says `running`, but nothing will run it again: it is **stuck**. The command line
finds it and says why:

```text
$ myapp get runs --stuck
RUN       STATUS   WAITING  RETRIES  STUCK   STARTED  ENDED  FAILURE
order/o1  running  -        0        failed  6s       -      -

$ myapp get run order/o1
RUN       STATUS   WAITING  RETRIES  STUCK   STARTED  ENDED  FAILURE
order/o1  running  -        0        failed  6s       -      -

stuck for 4s: its last turn failed: the flow calls sleep `rest` where its journal holds sleep `cool-down` at entry 3: changed flow code cannot replay this run
`retry run` moves it on

STEP       PHASE  KIND   STATUS  AT  UNTIL  TO  ERROR
reserve    main   step   done    6s  -      -   -
charge     main   step   done    6s  -      -   -
cool-down  main   sleep  done    6s  4s     -   -
```

Here a deploy renamed the sleep `cool-down`. Deploy the name the run knows, and then move it on:

```sh
myapp retry run order/o1
```

The run goes on after `charge`, which is not called again. If the cause is still there, the run is stuck again with a
new error, and the next retry is for that one. When the deploy stopped many runs, `myapp retry runs --prefix order/
--stuck` moves them all on ([retry or cancel many flow runs](../operations.md#retry-or-cancel-many-flow-runs)).

| Reason | What happened | Before the retry |
| --- | --- | --- |
| `failed` | The last turn failed, also the first: a panic, a turn past its maximum, changed code, too many lost claims | Fix the cause that `error` names |
| `cancelled` | Somebody cancelled the message of the next turn, or the turn itself | |
| `purged` | Somebody purged the run's mailbox | |
| `unknown` | The message is gone, and no outcome tells why, mostly as it is no longer kept | Look for the cause in the log |
| `notStarted` | No turn began the run: its first message was never sent, or is no longer kept | Did a flow or an actor start it? [Send it a `Start`](#start-a-child-again) instead of a retry |

**These runs are not stuck**, and a retry of one is refused:

- **It waits for a reply or a signal.** `WAITING` names it. A wait with a deadline is stuck when its timer is gone: a
  reply still moves it, its deadline does not.
- **Its step failed and is tried again.** `get run` says how often it failed, and with `-o wide` when the next attempt
  is due.
- **Its mailbox is paused.** `get run` says so; `resume` lets it go on.
- **Its type is paused.** `get types` says so, and `get run` does not; `resume type` lets
  [every run of it](../operations.md#pause-a-type) go on.
- **No node or worker runs its type.** Its next turn is due and waits
  ([what waits for a node](../operations.md#what-waits-for-a-node)).
- **The reply or the signal it waits for failed itself.** The run still waits for it. Find that message with
  `get outcomes --address order/o1 --status failed --handled false`, mend its cause and send it again with
  `retry message ID`. The run then goes on. **When it is the reply of a child that failed, do not retry the child
  first.** Send the reply again, then [retry the parent](#retry-a-run-whose-child-failed), which retries the child. If
  you retried the child already, the old reply still says that it failed, and the run fails with it, even when the child
  ends well. A run that failed this way goes on with `retry run`.

#### Start a child again

A run that a flow or an actor started answers its caller when it ends. Its first message, the `Start`, says who that is.
When that message failed, was cancelled or was purged, a retry sends it again, and the caller gets its answer. This
works as long as the outcome of the `Start` is kept, which is 7 days unless you [changed the
retention](core.md#configuration). After that the run says `notStarted`. A retry then runs it, but **the flow that
started it waits for ever**, and does not say that it is stuck. So send the `Start` yourself. It names the flow that
waits and the id of its request, which is the `MESSAGE` of that step:

```sh
myapp get run order/o1 -o wide      # the step `verify`, a request: MESSAGE is 0b5c…
myapp send verify/o1 --type Start --payload '{"reply": {"run": "order/o1", "request": "0b5c…"}}'
```

It also helps when the child was retried and is `done` already: it then sends its outcome. But a child with a
[`Flow::keep`](#removing-ended-runs) removes itself that long after such an end, and a later `Start` finds no run.

For an actor that started the run, the reply is `{"actor": "tickets/t1"}`. If the actor set a correlation id on its
route, add it: `{"actor": "tickets/t1", "correlation": "c1"}`.

#### Stuck runs from Rust

[`ActorClient`](http.md) does the same over the [routes of flow runs](http.md#flow-runs-over-http):

<!-- doctest
# async fn example(actors: cicada::client::ActorClient) -> cicada::client::ClientResult<()> {
@@8
# Ok(()) }
-->
```rust,no_run
use cicada::client::FlowRunsQuery;

for run in actors.list_runs(&FlowRunsQuery::new().stuck()).await?.items {
    if let Some(stuck) = &run.stuck {
        println!("{}: {} {:?}", run.run, stuck.reason.name(), stuck.error);
    }
    actors.retry_run(&run.run).await?;
}
```

`run.retry()` of a [handle](#retry-a-failed-run) is for a run that has failed, and refuses a stuck one. The tests are in
[flow_stuck.rs](../../crates/cicada-actors/tests/flow_stuck.rs).

### Removing ended runs

A flow can make its ended runs remove themselves ([ADR 0101](../adr/0101-a-flow-run-removes-itself-after-a-time.md)).
`Flow::keep` is `None` by default: an ended run stays in the store until it is deleted. It takes `&self`, so read the
time from the host's settings. One time holds for every end: done, cancelled or failed.

<!-- doctest
@@22
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() {
# use cicada::actors::{FlowActor, FlowRun, FlowState};
# let day = Duration::from_secs(86_400);
# let test = cicada::test::TestActors::builder()
#     .with(move |node| node.host(FlowActor::new(Report { keep: 30 * day })))
#     .build()
#     .await
#     .unwrap();
# let run = FlowRun::<Report>::named("2026-12-12");
# run.start(test.system(), "2026-12-12".to_owned()).await.unwrap();
# test.run_until_idle().await;
# let state: FlowState<String> = test.state(&run).await;
# assert!(state.removes_at.is_some(), "the end armed the removal");
# test.advance_time_by(31 * day).await;
# test.run_until_idle().await;
# assert!(!test.exists(&run).await, "removed after its keep");
# }
-->
```rust
use std::time::Duration;

use cicada::prelude::*;
use cicada::actors::{Flow, Step};

struct Report {
    keep: Duration, // from the host's settings, such as 30 days
}

impl Flow for Report {
    const TYPE: &'static str = "report";
    type Input = String;
    type Output = ();

    fn keep(&self) -> Option<Duration> {
        Some(self.keep)
    }

    async fn run(&self, step: &mut Step, _day: String) -> HandlerResult {
        step.run("render", |_key| async { Ok::<_, HandlerError>(()) }).await
    }
}
```

The time starts once the caller has the outcome, or, for a run without a caller, when it ends. The turn that sends the
outcome to an actor route, or the turn that ends a run without a route, sends the run `FlowMsg::Remove` due at that
turn's time plus the keep, and saves that instant as `FlowState::removes_at` (`removesAt` on the wire). At that time
the run goes with its children and their mailboxes, in one commit, and its watchers get `Stopped` (cause `stopped`).
The tests are in [flow_keep.rs](../../crates/cicada-actors/tests/flow_keep.rs).

| Run | With a keep |
| --- | --- |
| Started by a host: `FlowRun::start`, or a create and a plain `Continue` | Removes itself after its end |
| Started in an actor's turn with `FlowRun::start_in`, independent and without a caller | Removes itself after its end |
| With an actor caller: `FlowMsg::start(ReplyRoute::actor(..))`, or `FlowRun::start_child_in` | Removes itself once the outcome is sent |
| A child a flow started with a plain `step.send(id, Target::child(..), ..)`, without a reply route | Removes itself after its end |
| Requested by a flow (`Step::request_flow`, a flow's reply route) | Never: as a child it goes with its caller; created with `Target::create` it stays until deleted |

A run a flow requested arms nothing because its caller's cleanup may still send it `Cancel` through
[`cancel_flow`](#cleaning-up-after-a-cancel), and a send to a removed run would reject the caller's commit.

- **After the removal.** A send without a create to the run fails: in a turn it fails the sender's commit, and a
  host's `send` gets `NoSuchInstance`. A send with a create (`FlowRun::start`, `start_in`, a flow's `Target::child` or
  `Target::create`) makes a new run under the key, which starts from its first step and whose step keys repeat the old
  ones. A caller that may ask twice with one key after the keep remembers what it asked, or never repeats a key.
- **Children go without their cleanup.** The run's children are removed at once and run no cleanup: a run cancels or
  waits for what it started before it ends. A [container actor](containers.md#rules-for-hosts) that the run created
  goes too.
- **The saved instant decides.** A changed keep affects only runs that end afterwards. A `Remove` sent by hand does
  nothing before the saved time, on a running or cancelling run, or on a run that never armed one, whose outcome is then
  still sent. A keep that would end after `MAX_INSTANT` arms nothing.
- **A lost removal stays lost.** A run whose `Remove` was purged by an operator, or failed for good, keeps its
  `removes_at` and stays until it is deleted: nothing arms it again, as a `Continue` never arms a removal.

**Delete the runs that will not remove themselves.** Runs that ended before their flow had a keep, and runs whose
`Remove` was lost, stay. Delete them once: list the type's runs with their state, keep those whose `status` is `done`,
`cancelled` or `failed`, skip every run whose saved `reply` route belongs to a flow (`reply.run` is set), and delete the
rest with `delete_actor` (or `cicada delete actor`). Never delete a run that a flow requested: its caller's cleanup may
still send it `Cancel`, and a send to a deleted child fails the caller's commit, so the caller stays cancelling for
good.

<!-- doctest
# async fn clean(system: &cicada::ActorSystem) -> Result<(), Box<dyn std::error::Error>> {
@@15
# Ok(())
# }
-->
```rust
let mut cursor = None;
loop {
    let page = system.list_actors_with_state("report/", cursor.as_ref(), 100).await?;
    for run in &page.items {
        let ended = matches!(run.state["status"].as_str(), Some("done" | "cancelled" | "failed"));
        let requested = !run.state["reply"]["run"].is_null(); // a flow's route: its caller may still cancel it
        if ended && !requested {
            system.delete_actor(&run.address).await?;
        }
    }
    match page.next {
        Some(next) => cursor = Some(next),
        None => break,
    }
}
```

### Read a run's progress

Each journal entry keeps the time of the turn that saved it
([ADR 0093](../adr/0093-a-flow-journal-entry-keeps-its-time.md)), so a host shows a run's progress from its state,
without steps that only record the clock. This reads a run of [flow_resources.rs](../../examples/src/flow_resources.rs)
over HTTP:

<!-- doctest
# use cicada::actors::FlowRun;
# use cicada::client::ActorClient;
# use cicada_examples::flow_resources::{Capacity, SandboxJob};
@@3
# async fn progress<C: Capacity>(client: &ActorClient, run: &FlowRun<SandboxJob<C>>) -> anyhow::Result<()> {
@@9
# let _ = (reserved, finished);
# Ok(()) }
-->
```rust,no_run
use cicada::actors::FlowState;
use cicada_examples::flow_resources::{Finished, JobInput};

let state: FlowState<JobInput> = client.state(run).await?.ok_or_else(|| anyhow::anyhow!("no run {}", run.key))?;
let reserved = state.at("reserve"); // when the turn of the step "reserve" was claimed
let finished = state.at("finished"); // when the reply that closed the wait "finished" came
if let Some(Ok(reply)) = state.selected_reply::<Finished>("start") {
    println!("the workload gave {}", reply.output);
}
if let Some(wait) = state.open_wait() {
    println!("waiting in {} since {:?}", wait.id(), wait.at());
}
```

| Reader | Gives |
| --- | --- |
| `state.at(id)` | The time of the main entry `id`, of any kind. `None` for no such entry, or an old one saved without a time; `state.journal` tells the two apart |
| `state.selected_reply::<T>(id)` | The kept reply to the main request `id`, once a closed wait of either journal selected it (a cleanup wait on a main request counts). `Some(Err(..))` when it does not decode as a `T`. `None` for an id that is no main request, and while no closed wait selected it: no wait yet, an open wait, a reply kept before its wait, a first wait's loser, a reply a timed-out wait did not get |
| `state.open_wait()` | The wait the run is parked in or waits out: the last main entry while running, or the last cleanup entry while cancelling, when it is a wait or a signal without an outcome. `None` otherwise, also for the interrupted main wait of a cancelling or ended run. Its `id()` and `at()` say which wait and since when |

- **Which time.** The store time at the claim of the turn, the same `turn.now()` that sleeps and deadlines count
  from. A step's time is when its turn was claimed, before its closure ran, so a long step ends later than its `at`.
  The turn that closes a wait sets the wait's time again: an open wait's time says since when the run waits, a closed
  wait's when its answer came. A wait saved closed, as its reply came first, has the time of its one turn. Cleanup
  entries follow the same rules.
- **Older entries.** An old entry may have been saved without a time and is written back without one; an old open wait
  gets a time when it closes. A run created with a journal keeps the times it was given, or none.
- **Order.** A store clock that steps back can give a later entry an earlier time: the journal's order stays the order
  of the run.
- **Flow code.** Replay never reads the times, and `Step` shows none: flow code still reads clocks only inside steps.
  A reply turn still decides without the clock; it only records its claim time.

### List the runs

A run that fails for good tells no watcher and leaves no dead letter: its state says it, and a warning in the log. The
ready-made projection `FlowRuns`, `cicada.flow-runs` ([projections](core.md#projections-lists-for-a-screen)), lists the
runs of every flow, so failed runs are one read away without code of the host's. Declare it once, next to the flows, here
the build flow of [flow_runs.rs](../../examples/src/flow_runs.rs) (example 23):

<!-- doctest
# use cicada::actors::{FlowActor, FlowRuns, flow_routes};
# use cicada_examples::flow_runs::{BuildFlow, Compiler};
# fn app<C: Compiler>(compiler: C) -> cicada::app::App {
@@4
# }
-->
```rust,no_run
cicada::app::App::new()
    .host(FlowActor::new(BuildFlow { compiler }))
    .project(FlowRuns) // the list
    .routes(flow_routes) // GET /flows, and the routes of one run
```

You name no flow. The list takes every registered type whose contract is a flow's, also one of a worker in another
language. A flow that is registered later comes in with its first run. `ActorSystemBuilder::project` declares the list on
a node without an `App`. Nothing declares it on its own; `flow_routes` logs a warning when it is missing.

The host reads the failed runs, newest first:

<!-- doctest
# use cicada::actors::FlowRuns;
# async fn read(system: &cicada::ActorSystem) -> anyhow::Result<()> {
@@4
# Ok(()) }
-->
```rust,no_run
let failed = system.rows::<FlowRuns>().filter("status", "failed").descending().page().await?;
for item in &failed.items {
    println!("{} {:?} {:?}", item.source, item.row.failure, item.row.ended_at);
}
```

An operator reads them with `cicada get runs --status failed`, and [the stuck ones](#find-a-stuck-run-and-move-it-on)
with `--stuck`. A client in any language uses [`GET /flows?status=failed`](http.md#list-and-count-runs). The row of the
list in Rust does not say whether a run is stuck; the command and the route do.

There is one row per run, keyed `run`. Its `ord` is the run's creation time in milliseconds, so a descending read is
newest first. The filters are `type`, `status` and `phase`. The row (`FlowRunRow`), with times as RFC 3339 strings and
absent values as `null`:

| Field | Value |
| --- | --- |
| `type` | The flow's type name, `Flow::TYPE` in Rust |
| `status` | `running`, `cancelling`, `done`, `cancelled` or `failed` (`FlowRunStatus`) |
| `phase` | `ended` for a run that is `done`, `cancelled` or `failed`, else `active` |
| `failure` | The state's failure, at most 1000 characters; also on a cancelling run whose main code failed |
| `startedAt` | The run's creation time |
| `endedAt` | `FlowState::ended_at`; null while running or cancelling, and for a run that ended before flows recorded it |
| `waiting` | The id of `FlowState::open_wait()`, for a signal its name; null in a sleep, also one that ended while the next step retries |
| `parent` | The run's parent, for a child run |
| `labels` | The run's labels |
| `armed` | The id of the message that runs the next turn, `FlowState::armed`; null when the run waits for another message, or has ended |
| `retries` | How often the run was retried after a failure |
| `tries` | How often the unfinished step was tried, for a step with a retry policy of its own |
| `notRetryable` | Why a failed run [cannot be retried](#retry-a-failed-run) |

- One `FlowRuns` per node: a second is refused at start as a name declared twice.
- A read filters the runs by [label, parent, address and start time](core.md#filter-and-count-rows) too, and counts
  them. A host that shows a run's input, output or journal writes its own projection.
- An actor whose state is not a flow run's has no row, and the log has a warning with its address. This is an actor that
  only looks like a flow, or a run that a newer release wrote.
- `VERSION` is Cicada's, pinned with the row's schema in
  [`tests/contracts/cicada.flow-runs.json`](../../crates/cicada-actors/tests/contracts/cicada.flow-runs.json). When an
  upgrade raises it, the list is built again. Until that is done a read in Rust can serve rows of the version before,
  whose `phase` is `None`, and `GET /flows` says `complete: false`. To build the list again yourself, deploy once without
  `FlowRuns`, run `cicada delete projection cicada.flow-runs`, then declare it again.
- Rows lag the commit a little, as in every projection. A run's row goes when the run is deleted, a run that removes
  itself through [`Flow::keep`](#removing-ended-runs) included: a failed run of a flow with a keep is listed only until
  its removal time (`removesAt`). A host that must keep failed runs longer gives the flow no keep, or a longer one.

### Cancelling a run

Call `run.cancel()` on the [handle](#start-a-run-and-await-its-result) to end a running flow and keep its progress. It
sends `FlowMsg::Cancel`, as an actor does in its turn. That only queues it; **await the result** to confirm
cancellation. This test cancels the sleeping flow from the
[FlowMsg example](../../crates/cicada-actors/src/flow.rs):

<!-- doctest
# use std::time::Duration;
# use cicada::prelude::*;
# use cicada::actors::{Flow, FlowActor, FlowOutcome, FlowRun, FlowState, Step};
# use cicada::test::TestActors;
# struct Nightly;
# impl Flow for Nightly {
#     const TYPE: &'static str = "nightly";
#     type Input = String;
#     type Output = ();
#     async fn run(&self, step: &mut Step, _input: String) -> HandlerResult {
#         step.sleep("wait", Duration::from_secs(3600)).await?;
#         step.run("report", |_key| async { Ok::<_, HandlerError>(()) }).await
#     }
# }
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let test = TestActors::builder().with(|node| node.host(FlowActor::new(Nightly))).build().await?;
# let run = FlowRun::<Nightly>::named("n1").start(test.system(), "n1".to_owned()).await?;
# test.run_until_idle().await;
@@4
# let state: FlowState<String> = test.state(run.run()).await;
# assert_eq!(state.journal.len(), 1, "the saved sleep stays");
# assert!(test.pending(run.run()).await.is_empty(), "the timer is cancelled");
# Ok(())
# }
-->
```rust
run.cancel().await?; // queued; not cancelled yet
test.run_until_idle().await;
let outcome = run.result(Duration::from_secs(1)).await?;
assert!(matches!(outcome, FlowOutcome::FlowCancelled { .. }));
```

The Cancel turn runs no flow code. Its one commit cancels the armed Continue, sets status `cancelling` and arms a
cleanup Continue due now, with the flow's retry policy and Cancel's correlation id. Main progress stays saved.
Later turns run the cleanup; only its success commits `cancelled`. With the default empty cleanup, that takes one
more turn. A known rejected commit changes nothing and is not retried by the sender's policy. After a lost commit
answer, reread status or resend Cancel; cancelling and cancelled runs ignore it.

**Cancellation waits its turn.** Mailbox order `(deliverAt, seq)` applies; an execution already running may still
commit effects first. Earlier effects and reply/timeout decisions stay saved, but main code never resumes after
Cancel commits, not by a [retry](#retry-a-failed-run) either. Cancel itself stops no target or child. Give a request
[the message that stops its work](#stopping-the-work-of-a-request), and release other resources in
[`Flow::on_cancel`](#cleaning-up-after-a-cancel).

A cancelled run is terminal and readable until deletion or its [keep](#removing-ended-runs); use a new key for a new
job. Done and failed runs ignore Cancel. Any sender allowed to message the run can cancel it. Success is an ordinary
done turn, with no watcher notification; the cancelled Continue has no turn. Change hints are best effort: reread
status, even when using hints to refresh it.

| Control | Effect on a flow |
| --- | --- |
| `FlowMsg::Retry` | Runs a failed run again from where it failed; every other run refuses it, and so do [some failed ones](#retry-a-failed-run) |
| `FlowMsg::Cancel` | Commits `cancelling` and starts cleanup; keeps main progress |
| Cancel a pending Continue / cancel the running turn | Stalls the active phase without changing status; the running turn stops at a heartbeat only if cancellation wins before it ends |
| Pause | Holds pending messages, including Cancel, until resume |
| Purge | Discards pending messages, including a queued Cancel; does not end the run |
| Delete | Removes the run, descendants and mailbox; a queued Cancel never runs |
| `FlowMsg::Start { reply }` | Starts like Continue and saves the caller's route; the outcome goes there when the run ends |
| `FlowMsg::Continue` | Recovers the active main/cleanup phase; does nothing to done, cancelled or failed runs, except sending an outcome not sent yet |
| `FlowMsg::Signal { name, value }` | Keeps the signal for a [wait of its name](#signals-waiting-for-a-person); an ended run refuses it |
| `FlowMsg::Remove` | Removes an ended run with its descendants once its saved `removes_at` passed; does nothing otherwise ([removing ended runs](#removing-ended-runs)) |

A delayed Cancel is an ordinary scheduled message, not a hard deadline; the run may finish before it is handled.

### Stopping the work of a request

An actor that works for a run goes on when the run is cancelled. Say with the request which message stops it, and the
run sends that message by itself ([ADR
0116](../adr/0116-a-container-in-one-call-and-a-request-that-is-stopped-with-its-run.md)):

<!-- doctest
# use cicada::prelude::*;
# use cicada::actors::{ReplyTo, Step, Target};
# use serde::{Deserialize, Serialize};
# #[derive(Clone, Serialize, Deserialize)]
# struct Job(String);
# impl ActorRef for Job { const TYPE: &'static str = "jobs"; type Message = JobMsg; }
# #[derive(Serialize, Deserialize, JsonSchema)]
# #[serde(tag = "type")]
# enum JobMsg { Start { reply: ReplyTo<String> }, Stop }
# async fn build(step: &mut Step, name: String) -> Result<String, HandlerError> {
@@4
# }
-->
```rust
let job = Job(name);
let target = Target::child(&job, &NoState {}).on_cancel(JobMsg::Stop);
let build = step.request("build", target, |reply| JobMsg::Start { reply }).await?;
step.wait("built", &build).await
```

When the run is cancelled, or its main code fails, it first sends `Stop` to every request that has no reply yet. Then it
waits for the replies, and then it runs your `on_cancel`. So a run that is `cancelled` has none of this work still
running. The message goes out once, also when the node stops in between.

- **The actor must answer the request when it stops**, through the `reply` of its `Start`. The run waits for that
  without a deadline and stays `cancelling` until it comes. Give work that can hang a timeout of its own.
- For a child run, write `.on_cancel(FlowMsg::Cancel)` with `step.request_flow`: a cancel then goes down the whole tree.
  To wait for a limited time only, use [`cleanup.cancel_flow`](#cleaning-up-after-a-cancel) in its place.
- A request whose main wait timed out, or that lost a first join, gets the message too, but the run does not wait for
  it.
- A run that ends `done` sends nothing, and neither does one that you delete.
- Your `on_cancel` must not wait for the same request again. The cleanup journal holds the ids `{id}:cancel` and
  `{id}:wait` for it, so the request's id has at most 93 characters.
- Keep at most 500 of these requests open at a time, and fewer when your own `on_cancel` saves entries too. Each takes
  two of the 1,000 entries of the cleanup journal, and a run with more can never finish its cancel.
- Only a request takes `on_cancel`. On a plain `step.send` it fails the turn for good.
- An actor that is gone refuses the message, and the run stays `cancelling`, as for any send to a missing actor.

### Cleaning up after a cancel

Implement `Flow::on_cancel(&self, cleanup: &mut Cleanup, input)` to release resources after cancellation.
It defaults to success without effects and never runs after normal completion. It also runs after the main code failed
for good, and its success then ends the run `failed`, not cancelled. Each cleanup execution receives a
clone of the saved input and replays its own journal. `Cleanup` dereferences to `Step`: the same helpers and replay
rules apply, one new entry per turn, with a separate 1000-entry limit and ids. Step keys are
`<run address>/cancel/<id>`; request routes still name the run itself. Only `Ok` after replaying every cleanup entry,
with no new entry, commits `cancelled` in a separate turn.

`cleanup.failure()` tells the two causes apart: the main code's failure reason, or `None` after a `Cancel`. It gives the
same answer in every turn of the cleanup. An error that the main code [handled](#when-a-step-fails) is not a reason. An
error of the cleanup itself ends the run at once and is never seen through it.

**Cancel a child run.** A parent's `Cancel` stops no child run by itself, unless its request
[says so](#stopping-the-work-of-a-request), and deleting the parent deletes a `Target::child` run
at once, which then runs no cleanup. `cleanup.cancel_flow::<O>(id, timeout)` cancels the child that the
main request `id` of `step.request_flow` started, and waits up to `timeout` for its end, deciding by the main journal
alone:

<!-- doctest
# use std::time::Duration;
# use cicada::prelude::*;
# use cicada::actors::{Cleanup, FlowOutcome, Waited};
# async fn clean(cleanup: &mut Cleanup) -> HandlerResult {
@@6
# Ok(())
# }
-->
```rust
match cleanup.cancel_flow::<u32>("verify", Duration::from_secs(300)).await? {
    None => {}                                                 // never started
    Some(Waited::Received(FlowOutcome::FlowDone { .. })) => {} // it ended first
    Some(Waited::Received(_)) => {}                            // cancelled, or failed
    Some(Waited::TimedOut) => {}                               // still running: it goes on
}
```

| Main journal | `cancel_flow` |
| --- | --- |
| No entry `id`: the run was cancelled before the request | `None`; sends nothing |
| A closed main wait has the child's outcome, a first wait's loser that ended before the wait closed included | `Some(Received(outcome))`; sends nothing |
| No closed main wait names the request | `Cancel` to the child under `{id}:cancel`, then a wait with `timeout` under `{id}:wait`: `Some(Received(outcome))`, any of the three (a child that ended first ignores the `Cancel`), or `Some(TimedOut)` |
| A closed main wait names the request without its outcome (it timed out, or lost a first join) | The `Cancel`, then `Some(TimedOut)` without a wait |

Only a child of the run is cancelled: a main entry `id` that is no request, or a request made with `Target::create` or
to a run that existed, fails the turn for good with nothing sent, as such a run may have another caller. So does an
`id` over 93 characters. On a timeout the child goes on, and its late outcome is dropped. A child deleted by hand makes
the `Cancel`'s commit fail, as any send to a missing actor. The ids `{id}:cancel` and `{id}:wait` are stored in saved
journals and never change.

[flow_resources.rs](../../examples/src/flow_resources.rs) stops its sandbox, waits for confirmed removal, releases
capacity by the reservation's key, then reports. This is the body of its `on_cancel`:

<!-- doctest
# use cicada::HandlerResult;
# use cicada::actors::{Cleanup, MainReply};
# use cicada_examples::flow_resources::{Capacity, Finished, JobInput, Notices, NoticesMsg, Sandbox, SandboxMsg};
# async fn clean<C: Capacity>(cleanup: &mut Cleanup, capacity: &C, input: JobInput) -> HandlerResult {
@@10
# }
-->
```rust
let reservation = cleanup.main_key("reserve")?;
if let Some(start) = cleanup.main_request::<Finished>("start")? {
    if !matches!(cleanup.main_reply(&start)?, MainReply::Replied(_)) {
        let stop = |reply| SandboxMsg::Stop { reply };
        let stop = cleanup.request("stop", &Sandbox(input.job.clone()), stop).await?;
        cleanup.wait("stopped", &stop).await?;
    }
}
cleanup.run("release", |_key| async move { capacity.release(&reservation).await }).await?;
cleanup.send("report", &Notices(input.owner), NoticesMsg::Cancelled { job: input.job }).await
```

The main journal freezes when Cancel commits. Lookups consume no id, may repeat and keep the same answer throughout
cleanup:

| Lookup | Returns |
| --- | --- |
| `main_key(id)` | The main step's `<run address>/<id>` key, even if its result was never saved |
| `main_result::<T>(id)` | Saved main step result; `None` if the id is absent or the step [failed](#when-a-step-fails) |
| `main_request::<T>(id)` | Main request handle; `None` only if its send never committed |
| `main_reply(&request)` | `MainReply::Open` if no closed main wait names it; otherwise `Replied(value)` for a kept reply, or `Closed` without one |
| `main_journal()` | Raw main entries, without typed lookup protection or replies |

**An unsaved step may already have acted.** Release by `main_key`, with an
owner that is idempotent by key and records a released key before confirming. Already accepted creates still in
flight, and later creates, must then create nothing. Fencing only later messages cannot prevent a delayed create.
The worked example tests this contract for both capacity and container ownership.

`main_reply` reflects closed **main** waits, including an early first-wait loser's kept value. A reply arriving during
cleanup leaves an unclosed main request `Open`; wait on it in cleanup to use it. Cleanup waits can join their own
requests with main requests that no closed main wait names, including an interrupted main wait's requests. Each can
appear in only one cleanup wait. Closed main requests need new cleanup requests; replies while cancelling close only
cleanup waits and never rewrite the main journal.

Invalid ids, wrong entry kinds, non-main request handles and decode failures permanently fail typed lookups, even if
caught; a swallowed lookup error cannot finish cleanup. Fix the code and send public Continue. Raw `main_journal`
decoding is ordinary replayed code without this protection; `main_key` checks only id syntax.

| Situation | Recovery or limit |
| --- | --- |
| Cleanup code fails for good (a permanent error, on its last attempt, or a step's final error passed on) | The run ends `failed` at once with `cleanup: <error>` in its reason; Continue and Cancel do nothing. If the run was cancelled, or the cleanup saved an entry, it refuses a [retry](#retry-a-failed-run) |
| Cleanup refused by the runner, killed, panicking, or its Continue lost | Saved cleanup stays `cancelling` and the run is stuck; fix the cause and [move it on](#find-a-stuck-run-and-move-it-on) |
| Cleanup parks on a wait | Await its reply or saved deadline; Continue alone cannot supply a reply |
| Timed cleanup wait | Deadline starts at its own creating turn's claim, independently of the interrupted main wait |
| Cleanup commit rejected | Saves nothing; effects may already have happened. Public Continue repeats uncommitted work with the same key |
| Run deleted | No cleanup runs; core deletion removes descendants |

A cleanup's last send commits **before** the turn that records `cancelled`. An application notice can therefore
arrive earlier; reread status to confirm completion. No synthetic `Stopped` or `Failed` notification announces it.
Deploy the same cleanup code to every host and worker before cancelling runs that need it: equal contract hashes do not
prove equal code.

## Event

Create an `Event` with `EventState`, subscribe flow type names, then send `EventMsg::publish(input)`.
Each publication creates and starts one independent run per subscribed type **in one commit**.
`publish_batch(items)` supplies input `{ "items": [...] }`, so a batcher targeting PublishBatch feeds an event directly.
[flow_events.rs](../../examples/src/flow_events.rs) shows the full producer and host setup.

```mermaid
flowchart TD
    order["Order publisher"] -->|"EventMsg::Publish"| event["Order event"]
    event -->|FlowMsg::Continue| receipt["New receipt run"]
    event -->|FlowMsg::Continue| fulfil["New fulfilment run"]
    orders["Order publisher"] -->|BatcherMsg::Add| batcher["Batcher"]
    batcher -->|EventMsg::PublishBatch| digestEvent["Digest event"]
    digestEvent -->|FlowMsg::Continue| digest["New digest run"]
```

This is [flow_events.rs](../../examples/src/flow_events.rs): a topic delivers to existing actors; an event creates
independent flow runs. Each event commits its run creates and Continue messages together.
A failure after creation belongs to that run, not to the successful publication.

The run key is the publication’s message id, percent-encoded once. Do not reuse ids across jobs/events or manually
create runs whose keys could collide. `.` and `..` cannot key subscribed runs. Up to 100 unique flow types can subscribe.

An unknown/invalid subscribed target can fail the entire publication: remove stale subscriptions, then retry.
Registration alone cannot identify a flow; subscribe only flow types. On a non-hosting node, bad input may instead
create a run that fails its first message as `state`. Watch both events and flow types to see the two failure paths.
A run whose flow code fails on every attempt does not notify watchers: it ends `failed`, and its status and
reason say why. Watchers of a flow type still see turns that fail for good through a refusal, a killed turn or a panic.

**Recover such a run with Continue, not another publication.** Operator retry/redrive gets a new publication id,
and therefore new runs. Core deduplication only lasts for the retention window; existing runs retain their first input.
Unsubscribe stops future runs; deleting an event does not delete its independent runs. No publication history is kept.

## Payload depth limits

Wrapping values consumes the core’s 64-level depth budget. Constructors/sends and state writes enforce it.

| Container | Maximum nested payload/input depth |
| --- | --- |
| Supervisor child state / start payload | 61 / 60 |
| Dead letter | 61 as a value; deeper payloads use JSON text |
| Topic, scheduler, rate-limiter payload | 62 |
| Debouncer kept payload | 61 (a 62-level submission can enqueue but fails when stored) |
| Batcher item | 62 |
| Flow input / step result | 63 / 61 |
| Event Publish input / PublishBatch item | 63 / 61 |

A batcher can accept an item the event cannot place in flow state; the publication then fails and starts no runs.
Legacy deep values require the [upgrade procedure](../how-to/upgrading.md); retaining a payload does not relax send
or state limits. Exact wire shapes remain in [contract references](../reference/contracts/).
