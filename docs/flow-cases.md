# Cases for a flow engine

[fixtures/flows.json](../fixtures/flows.json) holds the rules of the flow engine as data. It is for whoever writes a
second engine in another language. The Rust engine runs every case in `cargo test -p cicada-actors --test flow_cases`,
the one in TypeScript in [flow-cases.test.ts](../typescript/test/flow-cases.test.ts). A new engine that passes them all
agrees with both on what one turn of a flow does. What a flow is and how you write one is in
[Flows](guide/actors.md#flows).

Each case is one turn. What a worker leases goes in: the state of the run and a message. What it reports comes out: the
new state and the effects, or a failure. Here is a whole case:

```json
{
  "name": "replay-calls-only-the-new-step", "rule": "replay",
  "flow": { "run": [{ "run": "account" }, { "run": "mail" }, { "return": { "id": { "$": "account" } } }] },
  "now": "2027-01-01T00:00:00Z",
  "state": {
    "input": null, "journal": [{ "kind": "step", "id": "account", "result": "a1" }],
    "status": "running", "armed": "m1", "replies": [], "cleanup": []
  },
  "message": { "id": "m1", "type": "Continue", "retry": "default" },
  "calls": [{ "key": "flows.case/r1/mail", "returns": true }],
  "expect": {
    "state": {
      "input": null,
      "journal": [
        { "kind": "step", "id": "account", "result": "a1" },
        { "kind": "step", "id": "mail", "result": true, "at": "2027-01-01T00:00:00Z" }
      ],
      "status": "running", "armed": "new:1", "replies": [], "cleanup": []
    },
    "sends": [{ "id": "new:1", "to": "flows.case/r1", "type": "Continue", "retry": "default" }]
  }
}
```

The step `account` is in the journal, so the turn does not call it again. It calls `mail`, saves the result and arms a
new `Continue`.

## Run a case

1. Write out the [short forms](#short-forms).
2. Write one flow that plays the program in `flow` with the steps of your engine, and host it under the type of `run`,
   the address at the top of the file.
3. Give your engine a turn with `state` and `message` for that address, with the time stopped at `now`.
4. When a step makes its call, take the next one in `calls`. Its `key` is the idempotency key that your engine passes.
   Let the call return `returns`, or fail with the text `reason` in `fails`. `permanent: true` there says that the
   error must not be tried again. With `takes`, let that much time pass first.
5. In the report of the turn, write the id of the first message it sends as `new:1`, of the second as `new:2` and so
   on, wherever the id appears. New ids are random, and a case cannot know them.
6. Compare the result with the whole of `expect`.

## What a runner must refuse

A case that cannot fail proves nothing. So a runner fails:

- a member that it does not know, in the file, a rule, a case, a program, a message or a call, or in the state or the
  payload that goes in. Your engine might read it as absent;
- a call that the turn makes and the case does not list, a listed call that it does not make, or another order;
- a rule without a case, a case whose rule is not listed, and two cases with one name;
- an `expect` that differs in anything. Compare JSON: a member that is `null` is not the same as a member that is not
  there, as another node reads the state that your engine writes.

The tests of the Rust runner, in `crates/cicada-actors/tests/flow_cases.rs`, check each of these.

## The file

| Member | What it holds |
| --- | --- |
| `format` | `1`. The file can gain rules and cases; a member that changes its meaning needs a new format |
| `about` | What the file is, in a few sentences |
| `run` | The address of the run in every case |
| `defaultRetry` | The policy that `"retry": "default"` stands for: the one a flow has when it names none |
| `rules` | The rules, each with an `id` and a `title`. Each has a case |
| `cases` | The cases, each with a `name` of its own and the `rule` it shows |

A case holds:

| Member | What it holds |
| --- | --- |
| `flow` | The program: the steps of the main code in `run`, those of the cleanup in `onCancel`, and the settings `retry` and `keep` where the flow has its own |
| `now` | The claim time of the turn |
| `state` | The state before the turn, as the store holds it |
| `message` | The message: `id`, `type`, and where they matter `payload`, `from`, `correlationId`, `retry`, `attempt` (1 when left out) and `failures` (0) |
| `calls` | Exactly the calls that the turn makes, in order. None when left out |
| `expect` | What the turn does |

`expect` is one of two forms. A turn that fails has only `fails`, with the `reason` and whether it is `retryable`.
Every other turn has these members, and one that is left out says that there is none:

| Member | What it holds |
| --- | --- |
| `state` | The whole new state. Left out, the state does not change, and a runner refuses a case that repeats it |
| `stop` | `true` when the run stops |
| `sends`, `creates` | As in the report of a [leased turn](guide/http.md#run-a-worker-over-http). A send without a `payload` or `headers` has empty ones, and a create without `child` is no child |
| `cancels` | The ids of the messages that the turn cancels |

## Programs

A program is a list of steps. A step is an object that its first member names, and that member holds the id of the
step.

| Step | What the flow does |
| --- | --- |
| `run` | A step with one call. `as: "text"` asks for a text instead of any JSON |
| `all` | A parallel step with `count` calls |
| `sleep` | Sleeps `for` a duration |
| `send` | Sends `message` (`type`, `payload`) `to` an address. `create` creates the target with `state`, `child`, `labels` and `pinnedTo` |
| `request` | A send whose reply the run waits for. `onCancel` is the message that stops the work. `as` is the type of the reply |
| `requestFlow` | Asks for a run of `flows.child` under `key` with `input`: a child, or with `child: false` a run of its own |
| `wait` | Waits `for` the replies of the requests with these ids. Without a `mode` there is one request. `all` waits for each, `first` for one of them. `timeout` sets a deadline |
| `signal` | Waits for the signal of this name, with `timeout` and `as` as above |
| `fail` | Ends with this error text; `permanent` when no attempt may follow. `cause` is the id of a step whose caught error is the cause |
| `return` | Ends with this output |

A `retry` on `run` and `all` is the step's own policy. A `catch` there holds the steps to do when the step fails for
good, after which the flow goes on. Without a `catch` the flow passes the error on. A flow that reaches the end of its
steps has the output `null`.

A cleanup has three more steps: `mainResult`, the saved result of a step of the main code, with `as` as above, or `null`
when there is none; `mainReply`, the reply to a request of the main code, as `"open"`, `"closed"`, `{"replied": value}`
or `null`; and `cancelFlow`, which cancels the run that a request asked for and waits for its end until `timeout`. A
`wait` in a cleanup names a request of the main code as `{"main": id}`.

Your runner puts the address for the reply into the message of a `request`, as the member `reply` of its payload.

A value in a program can hold these references:

| Reference | Its value |
| --- | --- |
| `{"$": id}` | What the step gave: a result, a list of results for `all`, a reply, a signal, or the text of the error that a `catch` took |
| `{"$input": true}` | The input of the run |
| `{"$mayHaveRun": true}` | Whether the next step may have run before |
| `{"$failure": true}` | In a cleanup, why the main code failed, or `null` |
| `{"$mainKey": id}` | In a cleanup, the idempotency key of a step of the main code |

A wait with a `timeout` gives `{"received": value}` or `"timedOut"`. A wait with the mode `first` gives the `index` of
the request in the list and the `value` of its reply.

## Short forms

Some cases need a full journal or a long text. These forms keep them short; write them out before you use the case:

| Form | Stands for |
| --- | --- |
| `"retry": "default"` | `"retry"` with the policy in `defaultRetry` |
| `{"$repeat": n, "of": item}` in a list | `item` n times, with `{n}` in its texts replaced by 0, 1, 2 and so on |
| `{"$chars": n, "before": "a", "then": "b"}` | A text of n times `x`, with the text `before` in front and `then` after it, when they are there |
| `{"$deep": n}` | A list in a list, n levels deep; `{"$deep": 1}` is `[]` |
| `{"$deep": n, "of": value}` | `value` inside n lists |

In `expect`, `{"$starts": "text"}` matches every text that starts so. It stands only where the rest comes from the JSON
decoder of the language.

## What the cases leave out

- **The pools**: `take_permit`, `take_place`, `release`, `give_back` and a grant that comes back.
- **A panic and a dropped future.** Each language has its own.
- **`replaying`, log lines, and `both`**, which saves what an `all` of two calls saves.
- **The check that the type of a target is registered**, and a message or a state that does not decode. Both happen
  outside the engine.
- **A pin or a label on a target that the send does not create.** It fails for good, before anything is sent. The types
  of an engine may refuse it first.
- **A state that the engine never writes**, such as an open wait in the middle of the journal.
- **A run over several turns.** Test whole flows in your own language.
