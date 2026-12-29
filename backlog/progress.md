# Progress

The notes of the work loop (ADR 0109). The loop reads Direction and the end of the Log at every start.

## Direction

The owner's standing decisions. Only the owner's word changes this section.

- 2026-12-24. Cicada need not be enterprise grade. Optimise for the experience and the speed of developing with it:
  launching actor systems and durable flows quickly, with containers. Breaking changes are allowed.
- 2026-12-24. Fix everything that makes sense from the two reviews of that day (the developer-experience review and
  the audit), and build the full TypeScript layer in this repository (ADR 0108).
- 2026-12-24. OpenSpec is removed; work is tracked in `backlog/` (ADR 0109). Builders and reviewers are subagents on
  `claude-opus-5-6`, but for the builders named in the next line.
- 2026-12-25. Builders of tasks without a design step that touch only `ts`, `examples`, `e2e` or `scripts` run on
  Sonnet. A task still blocked after review round 2 goes to a new builder on `claude-opus-5-6`.
- 2026-12-25. A task may take five review rounds. A round after the third looks only at the finding that is open and at
  what its fix touched.
- 2026-12-25. Two tasks in the crate `cicada` may be built at once when they change different files.
- 2026-12-25. K03 may change guarantee G6: a failed handler is run again only when the message's own retry policy, or
  else its type's, asks for it.
- 2026-12-26. Build the management API of `backlog/design/management-api/` (phase 8). An operator may pause a type, which changes
  guarantee S8, and may write the state of an actor. The list of flow runs covers every flow, so `FlowRuns::of` and
  `CICADA_FLOWS` go. The stock image keeps container logs for 30 days. A `read` token sees every state. Agent runs over HTTP,
  drain, allowed origins, orphans and attempts per step wait until someone needs them.
- 2026-12-26. Bun becomes a supported runtime of the TypeScript package, in another release than the management API: T13
  comes after phase 8 and does not start before that is released.
- 2026-12-26. Two tasks may be built at once when the TypeScript package (`ts`) is all they share. The one that lands
  second rebases, writes the wire types again and runs its checks again.
- Pushing `main`: no standing yes. Commit locally; ask before a push.
- A release, a tag, publishing a package or an image: no standing yes.
- 0.42.0 went out on the owner's yes of 2026-12-27, which is used up: a later push, a release and npm need a new one.
- 2026-12-27. After T13 comes new work: agent runs in the stock server, as Factory asked, first as a proof on a local branch
  that is not merged, and tokens that can be limited to actor types (ADR 0087 left that for later). This ends the wait of
  agent runs over HTTP of 2026-12-26. No push or release comes with it.
- 0.42.1 went out on the owner's yes of 2026-12-27, which is used up as well.
- 2026-12-28. The owner said yes to the push of `main` and the release of 0.43.0. It went out,
  and the yes is used up.
- 2026-12-27. The repository is public ("Cicada is public"). The documents say so, and ask for no account where none is
  needed (P06).

## Decisions

What was decided where the owner or a brief left a choice open: the date, the task, the decision.

- 2026-12-24, backlog. The order: audit fixes first, the TypeScript package beside them from the start, then dev
  mode, flows, containers, the smaller API changes, the stock server and the rest of TypeScript.
- 2026-12-24, backlog. The lease routes, `fixtures/`, the referee and the committed `docs/openapi.json` stay: the
  TypeScript layer needs them. The developer-experience review had proposed to cut them.
- 2026-12-24, backlog. Not planned, with the reason:
  - Collapsing `Turn`'s `_with` and `_raw` variants into builders: a rename across every actor, guide and consumer
    for little gain.
  - Moving `placement`, `node_down` and `job_graph` behind a feature, a permissive dev profile for the agents'
    security stack, and moving the agents to a repository of their own: each removes or moves something users may
    hold, so each needs the owner.
  - Dropping versioned contracts: `dev` replaces a changed contract (D02); `serve` keeps the check.
  - From the audit's smaller findings: the dead-letters actor rewriting its whole list on every failure; the Docker
    runtime inspecting every labelled container every 2 seconds; the job graph taking a late result from a deleted
    run of the same name.
  - An optional disk limit for agent runs: Docker can enforce one only on some storage drivers. A09 documents the
    risk.
  - Browsers calling a node directly (CORS, a narrow token scope): the owner has not asked for it.
- 2026-12-24, T01. The package is `@helico-tech/cicada`, one package with four entries. It is attached to releases
  as a tarball; publishing to a registry waits for the owner.
- 2026-12-24, L03. The catalog's door keys move to a `door` section; they are not kept in both places.
- 2026-12-24, A13. Added after the first E2E run on Colima and placed before the other crate tasks: until it lands,
  every gate on this machine is red on one test.
- 2026-12-24, A14. Added after the first gate run on this machine, and placed with A13: until it lands, the gate
  stops at the workspace tests.
- 2026-12-24, A04. An `Update` with the same schedule leaves the armed tick alone, so it no longer repairs a purged
  chain; `Start` does. The brief also asked that every old test pass unchanged, which contradicts this: the test of the
  correlation id now sends a changed schedule, with its assertions as they were.
- 2026-12-24, A15. Added after the gate on `32c0d03d` and placed right after A01, which has the same file in work. The
  gate's one failure is in `crates/cicada`, which that batch did not change, so landing goes on.
- 2026-12-24, A16. Added from what A05 found, after A06: a run could stay `cancelling` for ever.
- 2026-12-24, A07. Only a `Remove` cuts the collection of a container's outputs short; the brief also named `Stop`. A
  `Stop` just before the end keeps the outputs, so one just after it must too, and the cap bounds what is left.
- 2026-12-24, A16. Design approved: a new message `Withdraw` for both pools names the original request by its reply route
  and is always answered; an unknown request that waits for its retry is cancelled in the pool's mailbox in that commit.
  Both pool actors go to `VERSION = 2`; `Cancel` stays. ADR 0111 (A07 holds 0110).
- 2026-12-24, A12. Design approved: `serve --no-auth` always checks `Host`, `Origin` and `Sec-Fetch-Site`, on the API and the
  host's routes. Wider than the brief on names: besides loopback, every IP address, a name without a dot and `*.internal`
  pass, because rebinding needs a name in public DNS and containers must work without a setting. `--allowed-hosts` adds
  others; `HttpContext::refuse_web_pages` gives the check to a host's routes on a node with tokens. ADR 0112.
- 2026-12-24, T02. Design approved: `Cicada` with one method per call, `null` for one absent thing, typed errors, listings
  with `for await`. Added to the brief: `sendAndWait`, which K02 plans in Rust. Changed: the change stream reconnects
  without a last event id, as the node has no replay (ADR 0035). K02 matches `waitOutcome`: a failure is a value, and
  a message without a record says so.
- 2026-12-24, K06. Added from what T02 found. The decoder gets wider instead of the schema narrower, so that no contract
  hash changes.
- F03 design (2026-12-24): `step.run` keeps its signature; its `Err` is now the step's final error, saved in the
  journal as `stepFailed`. A helper that suspends no longer returns an `Err`: it stays pending and the runner drops the
  flow's future, or every `match` on a step would also see false errors. A step's error passed on, bare or as the
  `source` of another, ends the run at once; one made from its text alone is retried like any error of the flow.
  `FLOW_VERSION` 3 and ADR 0113 are shared by F03 to F07.
- D03 (2026-12-24): the hint for "no server named and the local node does not answer" names the app's `serve`, not
  `dev` as the brief says, because D02 is not there yet; D02 changes it. `CICADA_TOKEN` is not sent to the local default,
  as nobody named that server; a `--token` on the command line is.
- F05 design (2026-12-24): `step.all(id, calls)` and `step.both(id, a, b)`. Running calls always finish; what succeeded
  is saved, only the rest is tried again, and the first failed call in the list is the step's error. At most 100 calls.
  Against the letter of the brief: a node that dies in the middle of that turn calls all of them again, with the same
  keys. To save each result as it comes would need a commit in the middle of a turn, which changes a guarantee.
- The gate under load (2026-12-24): since `af2275d5` every gate was red on one test, each time another one, none of them
  a fault of a landed task. So no new builder starts while a gate is due and none is green: the ones at work finish,
  A22 lands, then the gate runs on a quiet machine. Reviewed work still lands, and that gate covers it.
- A07 and A08 (the owner, 2026-12-24): one more review round each, the fourth and last. A08 goes first, as it is nearest
  to its end: the actor checks the owner before it reads progress or collects, or the texts name the limit. A07 rebases
  on it: at the cap, read no more and go on to the files, even if the cut mark meets a conflict, with a test beside a
  `LogArchiver` (the reviewer's test is `target/review-3-race.rs` in its worktree). A07 holds the ADR number 0110.
- F08, after its first review (head `0498787d`): `App` refuses a projection whose source no `App::host` names
  (`crates/cicada-app/src/lib.rs`, `check_node_settings`), so a flow given by name works only without an `App`. The fix:
  `Projection` gets a provided method that names the sources another program hosts, empty by default; `FlowRuns` gives
  the ones added by name, and `App` skips those and still refuses a mistyped source of any other projection. It touches
  `cicada`, so its builder goes on when A23 has landed.
- T05 design: go. A handler changes `turn.state` in place and `setState` goes; a definition with `t` gives schema, check
  and type; unknown fields are accepted and dropped, as serde does; a 64-bit field is a `bigint` in a turn; `testTurn`
  rejects when the turn fails. Settled by the loop: the state counts as changed against what `parse` gave, so a worker
  that only reads never drops a field it does not know.
- F01 design: go. `FlowRun::start` gives a `FlowHandle` with `status`, `result(timeout)` and `cancel`; the calls of
  `ActorApi` that need no node move to a trait `ActorCalls` under it, which `ActorClient` implements too. A new kind of
  error, `TimedOut`, that K02 uses as well. Added by the loop: `ensure` of the ready-made actors takes `ActorCalls`.
- F04 design: go. `step.signal("approval")` and `signal_timeout`, `run.signal` from outside; a signal that comes early is
  kept, one per wait in order; one to an ended run is refused. A value of the wrong shape is dropped and the run waits
  on. Changed by the loop: the open wait keeps the reason of the last dropped one, so that it shows outside the log, and
  all kept signals together are at most 1 MiB.
- F07 design: go. `run.retry()` resumes a failed run at the step that ended it, with the same key; what worked is not
  repeated. Refused when the cleanup saved something, since it may have undone earlier steps. Changed by the loop: a
  cancelled run whose cleanup failed is refused too, as main code never resumes after a cancel. The retry of a parent
  whose child failed is F10, to be built before F09 fixes the flow cases.
- D02 design: go. `myapp dev` starts a node with `./.cicada/dev.db`, no tokens and no setting, and reads no `CICADA_…`
  variable, so a shell set up for production cannot reach it. It replaces every contract that changed, also after a switch
  of branches; only the builder's `replace_contracts()` can do that, never `serve`. ADR 0114. The same for a worker over
  HTTP, which is what a TypeScript developer has, is D04, to be built before S01.
- F06 design: go. The closure of a step returns any error type, `run_with` takes a retry policy per step, and
  `RetryPolicy::fixed`, `exponential` and `none` give no `Result`. The price: a closure with several `?` must name its
  error type at the end (`Ok::<_, HandlerError>(value)`), or it no longer compiles. Taken anyway, as a step that is one
  call of a service gets shorter and there is one method to know; the docs must name the compiler's error and the cure.
- C02 design: go. `step.container(id, run)` gives the end of every run of a container as data, and `into_success()` makes
  anything but exit 0 an error. The flow's runner stops the container of a cancelled run by itself, with a message saved
  beside the request (`Target::on_cancel`, ADR 0116), as a helper that the user must call would be forgotten. That part
  touches `cicada-actors`, which the task's line does not name: it is built after A26 landed, and no other task starts
  in that crate before C02 landed. That `containers.run`
  deletes its actor needs a delete in `ActorCalls`: C04.
- D04 design: go. `GET /types` says `replacesContracts` on a `dev` node, and a worker, in Rust or TypeScript, then
  registers its changed contract without a raise of the version. A type that the node hosts itself keeps the version rule,
  as its old decoder would still check the messages.
- K01 design: go. A type names its first state in `create_on_send()`; it is kept in the contract, so every sender reaches
  it, and it counts in the hash only when it is there. The create and the message are one transaction. That
  `ActorSystem::send` gives a dropped message as an `Ok` for the other types is K07, after it.
- K02: `wait_state` gives the value itself and `wait_outcome` an `Option`; one deadline covers a send and its wait.
- K04 design: go. `#[cicada::actor_ref(..)]`, `#[cicada::message]` and `#[cicada::state]` expand to what a user writes by
  hand today, with the same contract hash; `state` does not add `Default`, as a third of the states here have none. The
  feature `macros` is on by default. ADR 0120, as the waiting branches hold 0118 (K01) and 0119 (K03).
- L01 design: go. A node checks a create or a send with its own decoder only while its contract is the registered one;
  after that it checks like a node without the type. A bad raw value then fails in its turn on the new node (ADR 0121).
- L02 design: go. The store gives each life of an actor a number of its own, private to the store; a projection result
  names the life it was read from (migration 18, additive, an amendment of ADR 0102). A 0.40.2 node that still runs can
  cause the old fault until it stops.
- 2026-12-25, F07, A07 and K01 go on: the owner gave each one more round. K03's design is approved as written, with G6's
  new text; its four open points are confirmed. It starts when K01 has landed, as both change `actor.rs`, the wire types
  and the TypeScript worker.
- Order (2026-12-25): F10, then F09, then F02. F09 writes the rules down that F10 still changes, and T06, the longest
  TypeScript task, waits for F09; F02 changes the files of K01, and S01 behind it can run beside T06.
- F10 design: go. A wait that got a failed run counts as a failed step, so a retry of the parent goes back to it and the
  child retries itself by the same rules; a deleted child starts again from its input. Asked for besides: a signal or a
  permit behind a dropped wait is neither lost nor taken twice, and only waits are skipped on the way back.
- F09 starts beside K03, by the owner's rule for two tasks in `cicada`: F09 changes only `tests/fixtures.rs` there, which
  K03 leaves alone. In the tests of `cicada-actors` K03 adds one field to a few literals.
- F09 design: go. One file `fixtures/flows.json` with about 90 cases, each one turn of a flow, run in Rust through the real
  worker; the whole new state is compared, so T06 has to write the same JSON. Pools stay out until T07. No ADR of its
  own: ADR 0108 is corrected where it named a folder.
- K03, after its first review: a message without a policy now follows its target's type, so a place that turned "no
  policy" into a policy of one attempt has to stop doing that; `Scheduler::ensure` was one.
- F02 design: go. A host adds `App::routes(cicada_actors::flow_routes)`; `PUT` and `GET /flows/{type}/{key}`, and `signals`,
  `cancel` and `retry` below it. All five take a `worker` token, as a worker can already create, send to and lease every
  actor. `App::routes` is new because routes merged with `App::http_with` have no token check. The commands take one
  argument `TYPE/KEY`, not two as the brief says, as every other command does. ADR 0122.
- T06 design: go. `defineFlow` with `run(step, input)`; the state and the messages are Rust's, nothing new on the wire. A
  wait whose time is over gives `undefined`. Two open steps at once (`Promise.all`, a forgotten `await`) fail the run and
  name the steps, as nothing refuses them at compile time; `step.all` is for calls side by side. A step that waits never
  settles, so `finally` does not run there.
- S01 design: go. `cicada-server` hosts 12 ready-made actors, `cicada.container` and the flow routes; its settings are
  variables, `CICADA_FLOWS` and `CICADA_CONTAINER_IMAGES` among them. Every image may run unless that names some: a run
  over the wire cannot ask for a mount, a network or a privilege. The image's command is `serve`, which refuses to start
  without a token or `CICADA_NO_AUTH=true`; the Docker socket is in a compose file of its own.
- T08 is the first task that Sonnet builds, by the owner's rule of 2026-12-25. Agents that break code on purpose left ten
  `node` processes behind in their scratch copies; the loop stopped them. A mutation that hangs needs a time limit.
- Order (2026-12-25): K05 touches everything, so `backlog.py` holds what comes after it in the file until it is done, and
  it cannot start itself while K07 is in work. T09, T07 and T10 are taken by hand before it: they touch only TypeScript,
  `e2e` and `examples`, and run beside K07 instead of after K05. K05 comes when nothing is in work, then X01.
- K07 design: go. The typed `send`, `create` and `watch` of `ActorSystem` give a refusal as an `ActorApiError`, as the client
  and the traits do; the raw calls keep their result enums, which become `#[must_use]`. `create` and `watch` have the
  same trap as `send`, so they go along.
- K05 (2026-12-25): its design is written while T07 is built, as it changes no code. Its code starts when T07 and T10 have
  landed and nothing else is in work.
- K05 design: go, given to its builder once T07 and T10 have landed (`task/K05` at `4fb989de`). The core moves to the
  package `cicada-core`; `cicada` becomes a thin crate that re-exports it and the other crates behind features. The extra
  features `otel`, `tui` and `objects…`, the public `cicada::serde` and `cicada::schemars`, the two test projects as
  workspace members and ADR 0123 are all fine. The old lines keep working; log targets of the core become `cicada_core::…`.
- A07 (the owner, 2026-12-25): a sixth review round, limited to the three untrue sentences in the docs and the one extra
  test. It goes on beside T07, on `main` as it is now.
- T10 passed its review on 2026-12-25 (`task/T10` at `aed1d923`) and lands once its E2E class `TypeScriptFlowDockerTest`
  has passed, which needs Docker. K05's code starts on top of that branch meanwhile, against the line above: nothing else
  is in work, and T10's files stay as they are unless that class fails. A note for T10: one line in "Limits" of the
  TypeScript guide has 145 columns.
- The push and the release of 0.41.0 (the owner, 2026-12-25): yes to both, after the names of the owner's other projects
  were taken out of the commits that were not pushed yet. Those commits were written again: only `backlog/progress.md`
  changed in them, and their hashes. The hashes in `backlog/` are the new ones. The GitHub repository is public: keep
  names of other projects, their containers and their folders out of these notes, the briefs and the commit messages.
  This yes is for this release only.
- Speed (the owner, 2026-12-24): watch for what makes the loop faster, and say what was found.
- Speed, found 2026-12-24 at 20:30: the table Crates of `docs/architecture.md` has one line per crate, up to 13,556
  characters, so tasks in different crates conflict there: three rebases in one hour. A32 makes sections of it, and
  starts as soon as few tasks are in work.
- Order (2026-12-24): 16 of the open tasks touch `cicada` and run one after another, so the ones that open work in other
  crates go first: F01 (then F04 and F07 run beside a task of `cicada` alone), D01, F06. The file's order holds for the
  rest. C01 goes before A07, which changes the same code: A07 rebases on it when it goes on.
- 2026-12-26, M04: an operator write whose client went away gets its audit line too, and the logged path is encoded
  and cut, as a review showed lost and forged lines on a running server.
- 2026-12-26, M10 and M11. Built at once: they share only `ts` (see Direction).
- 2026-12-26, M11. The loop overruled the brief on the index of the correlation id: a B-tree on a digest instead of a
  hash index, which takes quadratic time when many messages share one id (256 s for 1,000,000 outcomes). A failure by
  the claim limit names no node, as no turn ran.
- 2026-12-26, M19 and M26. Built at once: both touch `cicada`, M19 only `api/`, M26 only `store/postgres/`.
- 2026-12-26, T15 beside M13. Both touch `cicada`; T15 changes the core's fuzz tests and perhaps `runtime`, the fix
  round of M13 the clients, the commands and the docs. T15 came from the review of M13: a gate can meet it at any time.
- 2026-12-26, M20 beside T15. M20 adds wire types and routes of container logs, T15 changes the core's fuzz tests and
  perhaps `runtime`: no file in common.
- 2026-12-27, T17 beside M21. T17 changes the locks in the core's PostgreSQL store, M21 adds wire types and routes of
  container files: no file in common.
- 2026-12-27, M16 beside M22: they share only the TypeScript package (the owner's word of 2026-12-26).
- 2026-12-27, M17 beside M22: they share only the TypeScript package too. ADR numbers: M22 0142, M17 0144.
- 2026-12-27, M17: a `null` in the body of a bulk action on actors is refused, as a script that lost its labels sends one.
- N02: the second change of its brief (a run ends soon after its door) is dropped. It needed another order of a run and a
  stop from the door to the agent, and the review showed runs that completed before and now failed, and doors that never
  recorded their end. A door that ends for another reason than its files still costs the agent's 5 minutes of waiting.
- N01: a limit is two words on a token's line, `hosts=` and `calls=`; the runner of agent runs has none.
- 2026-12-27, N03, the design. Accepted: the catalog file in `CICADA_AGENTS`, with the runner alone; a folder for outputs
  that node and runner share; routes by the key of the run; the transcript from the stored log, some 4 seconds late and
  without `delta`s; a stop as a route and not as a signal. Split into N03 (hosting), N04 (routes), N05 (TypeScript)
  and N06 (counts, models, thoughts).
- 2026-12-27, N04. The `end` of a transcript says `{"cut": true}` when the reader knows that events are missing. That a stop
  during the pull of an image still starts the container is only told there; N07 changes it. The memory and the time of many
  readers of one transcript are N08.
- 2026-12-27, N07. The start of a container gets a turn of its own only when what came before it took a second or more, as
  with a pull. An extra turn for every job made starts wait behind the pulls of others on a full node.

- 2026-12-29, R01. Borrow the run state and read only the facts needed. Setup names the container; each reader keeps its own decisions and errors.
- 2026-12-29, R02. Share the stored prefix through a hidden export. Keep the full name and both cleanup policies unchanged.

- 2026-12-29, R03. Apply hosting once when binding HTTP readers. Direct Rust readers keep their configured runtime.

## For the owner

Questions, blocked tasks, and what waits for a yes.

- To know: the Docker VM has 16 GB since 2026-12-25 08:39. Home-manager still sets 8 for that profile, and its next
  switch writes that back into `~/.colima/default/colima.yaml`; the owner changes it there.
- To know before you upgrade a project of your own to 0.41.0: with F02 `run` and `signal` are built-in commands, so a
  binary that has a host command of either name is refused at the start, on every command line, `serve` included. The old
  doc of `App::command` named "Factory's `run`". The cure is another name for that command; the upgrade guide says so.
- To know: on 2026-12-24 the Docker VM ran out of memory (8 GB for all projects), and the loop had part in it. Three loads
  ran at once: an image build of another project (20:38 to 21:16, not the loop's), the image build of our gate
  (21:03 to 21:16), and a million rows that A24's builder loaded at about 21:10. Between 21:12 and 21:16 local time the
  kernel killed the Java process of a FusionAuth container several times, which restarted by itself, and the Redpanda of
  another project once, which has no restart policy and was started again at 21:16, not by the loop. A server process
  of the PostgreSQL of another project was killed at 20:54 as well; it has a limit of its own of 3 GB, so the cause is
  not known. All were up and healthy at 21:23. A34 makes the loop careful, and the VM has 16 GB now.
- To know, no answer needed: on 2026-12-24, about 14:20 UTC, the builder of D03 ran a check by hand against
  `127.0.0.1:18099`. Its own node had not started, as the port was taken, so its commands reached another Cicada node
  there: they created the actor `e2e.counter/demo` and sent it two `Step` messages. That type exists only in the
  sample service. The builder of T02 had run such a node on that port 20 minutes earlier, with a throwaway store; that
  it was still up is likely, not proven. If you had a sample node of your own on that port, it now has that actor.
- **Factory asks for agent runs in the stock server** (2026-12-27, from its session, which says that its user agreed):
  `cicada-server` hosts `cicada.agent-run` and its two containers from a catalog file, in a worker process of its own that
  alone holds the Docker socket and the LLM key; a proof on a branch comes first. The Direction of 2026-12-26 lets agent
  runs over HTTP wait until someone needs them. The owner said yes to the proof on
  2026-12-27; whether it lands is decided on its result. Its case is one Linux machine with SQLite and a folder that both processes share, which a
  worker with `--server` ignores today.
- 0.43.0: not tried are Claude Code with a real key and model, a Linux host outside Docker, and a real S3 bucket.

## Machine

What the owner's machine gives the loop, checked on 2026-12-24.

- Docker is Colima, its `default` profile: `colima start`. The other profiles there belong to other
  projects; the loop starts and stops neither. New shells have `DOCKER_HOST` for the default profile's socket.
- Colima's containers see the home folder, the `Development` folder of the external disk and `/nix/store`. They do
  not see the temp folder of macOS, so the gate runs with `TMPDIR` under the home folder (see the Gate section of
  the work skill).
- `python3` is 3.15, `node` is 26, `cargo-deny` is 0.20.2 in `~/.cargo/bin`.
- The E2E suite on Colima, on `919c4403` with `TMPDIR` under the home folder: 108 of 109 tests pass, in 506 s with
  the first image builds. The one that fails is
  `AgentRunDockerTest::a_run_checks_out_of_a_reftable_mirror_on_both_images`; A13 has the cause. A gate before A13
  lands is red on that test alone: that is known, and not the batch's doing.
- The gate's checks on `c62baef0`: the script tests, the format check and clippy pass in the gate. The workspace
  tests fail on one test, `launcher::tests::a_worker_the_shell_does_not_exec_has_ended_only_when_its_group_is_empty`,
  because `sh` on the `PATH` is bash 5.3 from nix; A14 has the cause. Run by hand in the main checkout, every other
  test and check passes: 171 of 173 test binaries, the feature builds, the app alone, the dependency trees, the
  client tests and the advisories.
- The gate's worktree was made anew on 2026-12-24: the old one carried the repository's former path, and its
  build cache of 244 GB went with it on the owner's word.
- The Docker VM has 16 GB and 4 CPUs since 2026-12-25 (8 GB before), on the owner's word. The dev stack of
  another project was stopped for that restart, on the owner's word too; it was not started again.
- `/opt/homebrew/bin` is before the folder of nix on the `PATH`. On 2026-12-25 an install by Homebrew put its own `rustc`
  there for two minutes; the gate and a builder compiled with both and failed with E0514. The gate runs with
  `PATH="$HOME/.cache/cicada-tmp/toolchain:$PATH"` since then, a folder of links to the compiler of nix. After an E0514:
  `cargo clean` of the build folder that has files of both.
- "Cannot connect to the Docker daemon" while `colima list` says Running: the Docker socket and every forwarded port go
  through one `ssh` process of Colima, which may have 1,024 files open. On 2026-12-25 a `lazydocker` that had been open
  held over a thousand connections and used them all up; the E2E run of the gate failed from 14:06 on. Closing that
  program frees them, without a restart. Count them: `lsof -nP -U | awk '{print $1,$2}' | sort | uniq -c | sort -rn`.
- PostgreSQL in Colima is about 0.65 ms away from the host while the gate and three builders run, against 0.04 ms inside
  the container. A test that makes tens of thousands of round trips fails here on time alone; A15 has the one that does.
- 2026-12-26: from 07:52 to 10:51 the ports of new containers could not be reached from the host: Colima's host agent
  failed at every `failed to set up forwarding` (exit status 255, in `~/.colima/_lima/colima/ha.stderr.log`). `colima
  restart`, on the owner's word, mended it. When it comes back, `~/.cache/cicada-tmp/gate.sh` runs the gate beside
  `forward.py`, which forwards the ports of new containers through Colima's own ssh connection and cancels them after.

## Found

Problems seen outside the task at hand that did not become a task.

- 2026-12-24. In the main checkout `cargo test -p cicada-examples --test docs` fails on 16 links from the owner's
  local, ignored `reports/` folder into the removed `openspec/`. Worktrees and the gate do not have that folder. Ways
  out: the owner edits or moves those notes, or the link check skips what git ignores.
- 2026-12-24, P01. `cargo check` warns that `cicada-e2e` uses its dependency `cicada-agents` only in dev builds
  (`e2e/Cargo.toml:22`), and that `workspace.package.repository` is unused (`Cargo.toml`). Neither fails a check.
- 2026-12-24, P02. The doc comments in `crates/cicada-containers/src/actor/mod.rs:59` and `:65` still carry version
  notes (0.22.1, 0.34.0). `docs/guide/containers.md` says a job without a `VERSION` keeps its hash, which holds only
  while `CONTAINER_VERSION` is 0.
- 2026-12-24, A14. `crates/cicada-conformance/tests/interrupt.rs` (`sigterm_to_the_referee_kills_each_workers_group`)
  also takes for granted that the shell stays the parent. On bash 5.3 it passes, but no longer covers a shell with a
  child; the same `& wait` would fix it.
- 2026-12-24, A04. A due slot is still skipped when its tick waits for a retry, or was moved with `deliver_now`, and a
  `Start` or a changed `Update` comes after the slot: a turn cannot tell such a tick from a purged one. No task: it is
  rare and as before. The guide's "an armed tick that is already due runs first" is slightly too strong for it.
- 2026-12-24, A13. Small leftovers in `crates/cicada-sandbox/src/changes.rs`: the comments at `:4` and `:38` still
  call `HOME` empty, and a trust file that cannot be written ends the checkout `badInput` where the guide's table says
  `runnerFailed`. A program that clones a work-tree mount itself also needs `<mount>/.git` in `safe.directory`, which
  `docs/guide/agents.md:162` does not say.
- 2026-12-24, A13. `docs/how-to/upgrading.md` has no 0.41.0 section yet; the release needs one that names the rebuild
  of the agent images.
- 2026-12-24, A09. The 32 MiB cap of a transcript is per viewer, and nothing limits how many read ended runs at once.
  `docs/operations.md:341` names only the pull policy `never` for `docker image prune -a`; an image built on the host
  alone cannot start with `ifMissing` either.
- 2026-12-24, A09. `FolderOutputStore::read_logs` (`crates/cicada-containers/src/outputs/folder.rs`) reads the whole
  log again for every page of 500 lines.
- 2026-12-24, A05. ADR 0058 still says a grant notice that fails before its delivery frees the permit;
  `docs/architecture.md` has the rule of today. `crates/cicada-actors/src/flow.rs:3914` is a comment line of 147
  characters.
- 2026-12-24, A11. `-o json` leaves U+007F to U+009F raw, as the app guide says. `--max-body` and
  `docs/guide/app.md:356` speak of what `serve` takes; the limit covers the API's routes, not one a host adds with
  `App::http`. A host that colours its own error text now sees the codes, which the changelog does not say.
- 2026-12-24, A11. A client that is still sending a body over the limit can see a broken pipe instead of the 413.
  `crates/cicada-client/src/turns.rs` may then take a report that is too large for an unavailable server and send it
  again; not checked with a worker.
- 2026-12-24, A01. The upgrade guide's `SELECT count(*) FROM outcomes` works as written only for the default schema;
  with `PostgresOptions::schema` the table needs its schema in front. `docs/guide/http.md:251` is longer than 120
  columns.
- 2026-12-24, T01. `.github/workflows/ci.yml` installs no Node 26, which `client-tests` and now `typescript` need;
  automatic Actions are off, so nothing fails today. The brief of P01, the model for the task that opens a version,
  predates the package: the next one also runs `npm version X.Y.Z --no-git-tag-version` in `typescript/` (see
  `docs/how-to/releasing.md`).
- 2026-12-24, T01. `npm pack` in `typescript/` leaves a `.tgz` that `.gitignore` does not cover, and the header
  comment of `scripts/release-check.sh` has a line over 120 columns.
- 2026-12-24, A06. `docs/operations.md:449` promises too much: after an outage a node can still be reported when its
  heartbeat misses the monitor's next sample, 10 s later; "that heartbeat again before the next sample" would be
  exact. Only the doc comment of `Subscribe` in `topic.rs` says that a topic watches itself, and `Publish` now does it
  too.
- 2026-12-24, A16. From reading, not tested: an operator's retry copy of a message has no `from`
  (`crates/cicada/src/runtime/system.rs:1861`), so a flow run ignores a retried `Reply` of a pool, and a grant in it is
  not given back.
- 2026-12-24, A15. What still costs round trips one by one in `crates/cicada/src/store/postgres/store.rs`: `finish`,
  two per purged message; `lock_tree`, one per level, so a deep chain costs one per actor; an actor that a turn
  deletes by name; a watcher that no longer exists. No task yet: the first needs one `DELETE … = ANY` and one `INSERT
  … SELECT FROM unnest` per part.
- 2026-12-24, A15. `s6_pending_lists_the_mailbox_in_delivery_order_across_pages` on PostgreSQL failed once in three
  runs beside a build and passed alone: it needs its sends to land within 400 ms. A gate can fail on it when the
  machine is busy.
- 2026-12-24, A10. The door's `/mcp` still reads bodies of up to 4 MiB before it takes a place
  (`crates/cicada-sandbox/src/door/tools.rs:393`), and a half-sent body holds a place of the LLM requests without a time
  limit. A body of tiny JSON values can parse to several times its size. Each hurts only the run whose agent does it.
- 2026-12-24, A10. The door's 512 MiB hold with the few worker threads its CPU limit gives; a debug build with eight
  workers peaked at 938 MiB. A host that sets a high `cpuMillis` may need more memory, which `docs/guide/agents.md`
  does not say.
- 2026-12-24, A12. From reading, not run: on a node with tokens whose host merges `refuse_web_pages(dashboard())`, a
  path without a route may answer 403 with the hint on `--allowed-hosts` when it is called by a public name; axum
  merges the two default fallbacks. The API's routes are not affected.
- 2026-12-24, A16. A hand-written `Withdraw` with a wrong message id in its reply route can cancel another run's
  pending request in the pool; the helpers and `Step::reply_to` cannot.
- 2026-12-24, T03. A JSON Schema `number` becomes `number`, but the client reads a whole number beyond 2^53 as a
  `bigint`. PostgreSQL writes an `f64` of 1e17 without an exponent, so a very large float can come back as a `bigint`
  against its type. The parser half was run, the PostgreSQL half not.
- 2026-12-24, D03. `send --wait -o json` that times out after a failed attempt gives `"error": null`; the error of
  that attempt is only in the `error:` line.
- 2026-12-24, A20. A worktree whose base is older than A20 does not take the lock, so its E2E run still tears a
  running suite down: rebase it first.
- 2026-12-24, A03. On SQLite a `failed` listing, and one for an address that is a prefix of more than 10,000 outcomes
  of longer addresses, still go by status or time across all actors: about 225 ms a page at worst on 1M outcomes, as
  before.
- 2026-12-24, A31. TypeScript, for T10: the guide's part on the change stream (`docs/guide/typescript.md:212`) does
  not name the `ResponseError` of a stream that is not UTF-8. `worker.ts`, `#lease`: the worker waits for the release
  of leases that came too late before it asks for turns again (A31).
- 2026-12-24, A27. `crates/cicada-agents/src/run.rs:556` is one column too long (A27).
- 2026-12-24, F07. An agent run whose container was asked for always saves entries in its cleanup
  (`crates/cicada-agents/src/run.rs:1114`), so such a failed run cannot be retried. That is right, as its container is
  gone; `docs/guide/agents.md` could say in one sentence to start a new run.
- 2026-12-24, A34. A34. `images/agent/Dockerfile` builds with cargo's default number of jobs in the same suite; its
  peak memory is not measured. `.claude/skills/work/SKILL.md` says to wait for room when the gate fails with
  `docker-memory:`, but the same prefix is printed when Docker is down. `e2e/README.md` does not say that a direct run
  of the suite skips the check.
- 2026-12-24, A26. A26. `crates/cicada-actors/tests/flow_handle.rs`: `the_timeout_covers_a_read_that_hangs` asserts 6
  s for a timeout of 5 s, so its name no longer fits. `docs/guide/design.md`, "Two things can still lose the poll": an
  operator's purge or cancel does too. Many comment lines in `crates/cicada-actors` are over 120 columns, which no
  check sees.
- 2026-12-24, A21. A21. The lists of actors, messages, turns and the mailbox in the terminal UI stop at 1,000 rows
  without saying so (`crates/cicada-app/src/tui/fetch.rs`, `screen`).
- 2026-12-24, A37. A37. `docs/guide/containers.md`, near `:148`: a delete before `outputsUntil` leaves the stored log
  without its actor; the prefix `cicada.container/run-` also lists the actors of calls that still run; a call that was
  dropped between its create and its first message leaves an actor in the phase `new`, which never becomes `removed`.
  The text there names none of the three.
- 2026-12-25, A38. A38. For T08: `typescript/test/live.test.ts` runs against the sample node; check that it serves the
  flow routes of F02. `docs/how-to/releasing.md`, "Memory of Docker": the check stops at once when Docker is down.
- 2026-12-25, K02. For T10: `sendAndWait` in `typescript/src/client.ts`, near `:267`, counts its `timeoutMs` from the end
  of the send; in Rust one deadline covers the send and the wait. `crates/cicada-containers/src/calls.rs` has three
  loops of its own that wait for a state; `cicada::runtime::wait` could serve them.
- 2026-12-25, A39. A39. The gate does not run `cargo doc` with `-D warnings`; two broken links stayed unseen for days,
  and are fixed now. A check of its own would find the next ones. Two lines of 122 columns:
  `docs/how-to/upgrading.md`, "A turn of a worker over HTTP that watches needs", and `docs/guide/core.md:905` breaks
  early.
- 2026-12-25, F07. F07. The doc of `FlowMsg::Reply` does not say that an ended run that cannot be retried also gives
  back a late grant for its own request, and the index row of ADR 0113 leaves out that it changes 0092: for the next
  task in `flow.rs`.
- 2026-12-25, F07. F07. F06's step warning in the log prints a reason of more than one line over several lines
  (`crates/cicada-actors/src/flow.rs`).
- 2026-12-25, K01. K01. The help of `cicada send --create` does not say that the actor stays when its payload is then
  refused, only the app guide does; with `-o json` such a command prints the error alone, so a script does not learn
  that the actor exists now (`crates/cicada-app/src/operator.rs`).
- 2026-12-25, F10. F10. A reply that comes after its timed wait ran out, while the run still goes on, is dropped; a
  later retry then waits the whole time again and fails, though the child is done (`accept` in
  `crates/cicada-actors/src/flow.rs`). A late reply to a run that has failed is kept.
- 2026-12-25, F10. F10. A flow asked for with plain `step.request`, without an initial state, and deleted before the
  retry fails the parent's turn, and the parent stays running; `request_flow` always creates its child, so the
  documented way is safe.
- 2026-12-25, K03. K03. ADR 0023 says that a notification ends `failed` at once "only without such a policy"; one
  whose handler returns a permanent error does so too. `examples/src/steps.rs` advises a retry policy on each send,
  where `Actor::retry` is now the first choice.
- 2026-12-25, F09. F09. ADR 0047 says that no number in `flows.json` can lose its spelling; `2.0` and `3.0` are there,
  which JavaScript writes back as `2` and `3`. Compared by value it does no harm.
- 2026-12-25, F02. F02. The doc of the flow calls in `crates/cicada-client/src/flows.rs` says that a server without
  the routes answers 404; with a `worker` token it is a 403. `send --wait=0s` prints "timed out after 0ns"
  (`crates/cicada-app/src/operator.rs`).
- 2026-12-25, F02. F02. `FlowRun::start` on a running run sends a fresh `Continue`, which gives its failing step all
  attempts again, as its doc says; `PUT /flows/{type}/{key}` does not.
- 2026-12-25, T06. T06. The worker waits for the release of a held-back lease before it tells an error of the next
  request, up to 10 s when the node hangs (`#lease` in `typescript/src/worker/worker.ts`).
- 2026-12-25, S01. S01. After a clean stop of `cicada-server dev`, `dev.db-wal` and `dev.db-shm` stay beside `dev.db`;
  the cause is not known. The test that compares the table of `docs/guide/server.md` with the binary does not run in
  the gate's docs checks.
- 2026-12-25. The work skill gives a Sonnet task that is blocked after round 2 to a new builder in the same worktree. The
  harness refuses git outside a builder's own worktree, so that builder commits on `task/<id>-fix`, from the head of
  `task/<id>`, and the loop moves `task/<id>` forward to it (T08).
- 2026-12-25, A41. A41. A store that opens still fails on one broken answer (`connect_with`), which a host sees at its
  start; the tests of `cicada` try again there, those of other crates do not.
- 2026-12-25, T07. T07. In the TypeScript engine a duration text that is no duration, given to `step.sleep` or as a
  container's `timeout`, refuses the turn, so the run stays as it is instead of ending `failed`; the types catch
  literals. `isoDuration("10m")` writes `PT600S`, Rust writes `PT10M`; the node reads both.
- 2026-12-25, T10. T10: one line in "Limits" of `docs/guide/typescript.md` has about 145 columns, and `run_in` in
  `e2e/tests/suite/typescript_flows.rs` does not set `kill_on_drop`.
- 2026-12-25, X01. X01: a flow's input needs `#[derive(Clone)]` beside `#[cicada::state]`, which a newcomer learns
  from error E0277; and `get run` shows `WAITING -` while a run sleeps, so that only the journal in `get actor` tells
  a sleep from work.
- 2026-12-25: `scripts/ci/typescript.sh` cleans up with `while pkill -P $$`, and takes a `pkill` that cannot run (exit 3)
  for "no process left", so it leaves its command running. Seen when macOS could not reach its service `sysmond`: from
  about 18:00 `pgrep` and `pkill` failed on this machine, and with them the script test
  `test_an_interrupted_typescript_check_stops_its_node`. The same test had passed at about 17:55.
- 2026-12-26, M02. The header of the terminal UI adds up the running turns of nodes only, so those of workers over HTTP are
  missing there (`crates/cicada-app/src/tui/ui.rs`).
- 2026-12-26, M18. `docs/how-to/upgrading.md` has no section for 0.42.0 yet. It needs one before the release, with the
  breaking changes of phase 8: `ContainerJob::CLEAR_STORE` is the first; the changelog has its step.
- 2026-12-26, M06. For M07: the handler of a projection's rows in `crates/cicada-axum/src/handlers.rs` would answer 500 for
  the new `RowsError::VersionRemoved`. No request reaches it until M07 adds the parameter for the version.
- 2026-12-26, M06. For M07: on PostgreSQL a page of rows by parent reads every row of the projection (2.7 ms at 10,000
  rows), and no test looks at that plan. Measure it when the list of flow runs filters by parent.
- 2026-12-26, M24. For the upgrade section of 0.42.0: a host that reads a container on from its store passes
  `end.read_from()` to the runtime, not `end.cursor`; its own `ContainerRuntime` sets `ContainerSummary::id`.
- 2026-12-26, M25. A narrow gap stays with several nodes: when a refused type is accepted again, a node that has not
  scanned since (60 s at most) sends no hint for an actor deleted in that time. `docs/architecture.md` states the condition,
  `docs/guide/http.md` does not; M23 writes the guide's section on live hints and adds it there.
- 2026-12-26, M03. For the upgrade section of 0.42.0: inside `App::routes`, `flow_routes` gets a `.routes(flow_routes)` call
  of its own; merged into a plain `Router` its routes need `operator` now. The changelog has the other removed names.
- 2026-12-26, M05. For the upgrade section of 0.42.0: migration 19 is additive. A 0.41.0 node that is running goes on
  beside the new ones (tried on both stores), but one that starts again is refused.
- 2026-12-26, M10. For the upgrade section of 0.42.0: the pools are at contract version 3 and the dead letters at 2, so
  a node of 0.41.0 runs no turns of them once a new node that hosts them has started. The way from 0.16 straight to
  0.42.0 does not say how to find a letter deeper than 61 levels: `export` and `convert` of the example show it as
  `payloadJson`.
- 2026-12-26, M11. For M12: the HTTP guide says that nothing sets `dismissedAt` yet; M12 changes that sentence. For the
  upgrade section of 0.42.0: the schema is at 25; with one correlation id on 1,000,000 outcomes a listing by that id
  still takes 2 to 4 s on PostgreSQL (ADR 0130).
- 2026-12-26, M26. `projection_lag` takes 150 to 240 ms a page at 1,000,000 actors on PostgreSQL, also when nothing is
  behind; each node reads it once a minute. No test runs on PostgreSQL 12, the minimum since 0.42.0: a reviewer ran it
  by hand, and only four tests fail, as they read a column of version 14.
- 2026-12-26, M19. `CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features` fails once when it rewrites the
  document, as `crates/cicada/tests/scopes.rs:83` compiles it in. The next run passes.
- 2026-12-26, M19. For the upgrade section of 0.42.0: the container jobs have base contract version 2, so the nodes and
  workers that host one type are upgraded together.
- 2026-12-26, M08. For M27: take out "Do not retry a `Reply`: ..." at "These runs are not stuck" in
  `docs/guide/actors.md`, and "A retry of the `Reply` does not: ..." in ADR 0133.
- 2026-12-26, M27. `POST /messages/{id}/retry` ignores a request body without a word (older than this task).
- 2026-12-26, M27. For M12: take the sentence on redriven messages and `bulk-retry` out of `docs/operations.md` once a
  redrive marks its failure. A retried grant `Notify` of the permits or the placement sends a second `granted` with the
  same grant number; the receivers know the number, so nothing is granted twice.
- 2026-12-26, M27. For the upgrade section of 0.42.0: upgrade the nodes before a worker over HTTP that hosts the dead
  letters, and retry nothing of `cicada.supervisor` until all its hosts are upgraded.
- 2026-12-26, M12. On the command line `--prefix "$UNSET"` is `--prefix ""`, which selects every open failure, or every
  waiting message for `cancel messages`. For failures the docs say so. In the TypeScript client a bulk selection that is
  an instance of a class with getters can still lose a filter; plain objects cannot.
- 2026-12-26, M12. For the upgrade section of 0.42.0: dismiss failures only once every node is on 0.42.0.
- 2026-12-26, M09. `bulk-cancel` with `runs` always asks again: when one call takes over 5 s and those cancels fail, a loop
  on `more` may never reach the last of the named runs. The guide does not say it. `cicada.list` and `containers.list` of
  the TypeScript client still send a label `undefined` as text; a retry of messages by `ids` has no time limit.
- 2026-12-26, M13. ADR 0137 says the totals are read "in the same statement"; they are sums of several statements on one
  clock. `docs/operations.md` says that the version before an incomplete one was still served, also where there is none.
  The Rust client's error on the counts of an older node does not name 0.42.0. No screen of the terminal UI shows
  projections. For the upgrade section: upgrade nodes before clients that read `/stats`.
- 2026-12-26, M20. `read_logs` of the folder store reads the file from its start for every page, so paging a full log takes
  quadratic time. A sample node warns at its start that its pool of 20 connections is one short of what it may need.
  `ClusterRestartTest` failed once with lost claims while a fuzz run used the machine, and passed alone.
- 2026-12-27, M20. For the upgrade section: a host command named `logs` needs another name; an `OutputStore` that drops
  lines implements `keeps`. A log that only an archiver stored is told as `cut` after the end, also when it is whole.
- 2026-12-27, M15. The terminal UI says `active` for an actor of a paused type, and `get run` does not say that the type of
  the run is paused. T17 looks whether a changed contract gets through under steady creates.
- 2026-12-27, M15. The guide does not say that new claims of every type wait up to 5 s behind each pause of a type while an
  old claim hangs: no script should loop on that `503`. With a `socket_timeout` of 5 s or less such a pause can end as a
  plain `store-unavailable`. For the upgrade section: a pause of a type holds once every node is on 0.42.0.
- 2026-12-27, T17. After a socket timeout the abandoned statement goes on waiting in PostgreSQL (seen: 82 s) and keeps its
  place in the queue of a lock (`timed`, `store/postgres/store.rs`).
- 2026-12-27, M21. The log route answers 404 for a gone job that has stored files and no log. On exFAT a crash between two
  steps of `cicada download` can leave an empty file under the name. For the upgrade section: a host command named
  `download` needs another name; an `OutputStore` that wraps another passes `open_file` on.
- 2026-12-27, T17. `types_turn` casts a setting of PostgreSQL to a number and relies on the order in which a `WHERE` is
  worked out; a `CASE` would settle it. A node that froze for over 5 s while it registered has to be started again.
- 2026-12-27, M16. `cicada get run` (`operator/flow_runs.rs:98`) advises `retry run` also for a run whose state does not
  decode, which does not help it. `crates/cicada/tests/scopes.rs` fails in the run that rewrites `docs/openapi.json` and
  passes on the next. For the upgrade section: a host command named `replace` needs another name.
- 2026-12-27, M22. An absurd `AWS_POOL_IDLE_TIMEOUT` still prints a panic of a background task of `hyper-util`, without
  harm; ADR 0142 says that only the place of a panic is logged. No test of the repository covers a stream that panics half
  way (`crates/cicada-server/src/guard.rs`); the review tried it. A folder that takes nothing is cleaned before the token
  is checked. At the release: `docs/guide/server.md:28` clones the tag of 0.41.0, whose image has no `CICADA_OUTPUTS`.
  For the upgrade section: `cicada.container` is version 2, so upgrade all its hosts together.
- 2026-12-27, M17. After a yes `cicada delete actors` sends the listed addresses: 1000 keys of over 1 KB on average pass
  the limit of the body, a 413 with nothing deleted; `--yes` avoids it. "No actor created since the question goes" leaves
  out a new child of a listed actor and an address that was created again (`docs/operations.md:564`, ADR 0144, the help).
  For the upgrade section: code that matches every `OpError` adds `DeleteStopped`.
- 2026-12-27, M23. `GET /flows` and `GET /containers` ignore an unknown parameter without a word, as the other lists do; a
  `400` would be safer. The served document names the errors of the flow, container and worker routes only as `default`.
  Routes nested under a prefix still show in `operations` of `GET /node`. At the release: the READMEs of the TypeScript
  examples download the package of 0.42.0.
- 2026-12-27, T19. `serve` and `worker` share the help of `--store-pool-size`, so `worker --help` names `--types none`,
  which only `serve` takes. `an_open_wait_does_not_hold_up_the_stop_of_the_node` keeps a sleep of 300 ms: on a slow
  machine it can pass without testing the wait.
- T13: no test pins the forms of `NO_PROXY` that the guide names for a worker on Bun, but the exact host. A later Bun could
  make that text untrue without a red check.
- N01: a `FlowHandle` with a limited token, at an address under a prefix of `App::routes`, names the missing operator scope
  instead of the words of its line. The command line does it right.
- N03: a start of a flow with a bad request gets a `422` that does not name the wrong field
  (`crates/cicada-actors/src/flow/routes.rs:429`): "State does not match the registered schema". For a run with a long
  spec that is little help.
- P06: `docs/how-to/test-a-worker.md:28` installs the referee from v0.29.1, and `images/agent/Dockerfile:9` names 0.36.0 in
  its example. Both can follow the version at the next release.
- N03: a `worker --server` whose node goes down while it registers its types ends, and needs something that starts it again
  (seen by the reviewer in a trial with kills). One that has registered waits for the node.
- N03: a job whose state a node cannot decode has no row in `cicada.container-jobs`
  (`crates/cicada-containers/src/container_jobs.rs:55`), so the removal of old files does not spare it. Not real today: for
  whoever raises `CONTAINER_VERSION`.
- N04: `crates/cicada-core/src/runtime/system.rs:1323` has a rustdoc link that does not resolve, `TurnSend::retry_of`.
- N05, small things of the TypeScript package: the guide does not say that the fields of an unknown event need `event as
  UnknownEvent`; `event.kind === "other"` compiles; `DownloadOptions.signal` lacks `| undefined`, which matters under
  `exactOptionalPropertyTypes`.
- N07: `crates/cicada/tests/scopes.rs` fails once with `CICADA_UPDATE_OPENAPI=true`, as it embeds the old document.
- N06: the pinned Claude Code 2.1.346 does not know `claude-opus-5-6` and asks for the beta `context-1m-2025-08-07` with it. A
  newer pin is worth a look; the recorded streams and `claude_code.mjs` show what changes.
- N06: a `compact_boundary` with a `preservedSegment` and no `preservedMessages` would keep a `headUuid` that is gone
  (`crates/cicada-sandbox/src/runner.rs:665`). The pinned version always writes both.

## Log

One line per landed task and per gate run: the date, the id, what users get.

- 2026-12-24. The backlog was written: 51 tasks in 8 phases. Nothing is built yet.
- 2026-12-24. On the owner's yes: the two hooks of the retired docs session were removed, the pre-push hook was
  installed again at the repository's new path, and the stale worktree entries were pruned.
- 2026-12-24, P01. Version 0.41.0 is open; the unused workspace dependencies `http` and `tower-http` are gone.
- 2026-12-24, P02. The guides say how Cicada works today; what an older version did is only in the upgrade guide.
- 2026-12-24, A14. The launcher's test passes whatever shell `sh` is, bash 5.3 from nix included; users see no change.
- 2026-12-24, A04. A `Start` or `Update` at boot no longer skips a slot that is due; a supervisor's window of any
  length counts its restarts.
- 2026-12-24, A13. An agent run checks out of a mounted repository that another user owns, as on Colima; users rebuild
  their agent images.
- 2026-12-24, A09. Opening the transcript of an ended run reads at most 32 MiB and says when the file is larger; the
  guides name the disk an agent run can fill.
- 2026-12-24, gate with E2E on `32c0d03d` (P01, P02, A14, A04, A13): red. The script tests, the format check and clippy
  pass; the workspace tests stop at `a_delete_of_a_tree_of_40000_actors_takes_a_bounded_number_of_locks` (A15), so the
  crates after `cicada` and the E2E tests did not run.
- 2026-12-24, A05. A flow that waits for a permit or a place gets its answer when a store call of the pool fails: the
  grant is kept and told again, and no permit leaks.
- 2026-12-24, A11. The command line shows control characters in stored text escaped, so a message id cannot drive the
  terminal; `serve` takes `--max-body` (`CICADA_MAX_BODY`).
- 2026-12-24, A01. A bulk retry with a filter sends each failed message once, however often and from however many
  places it runs; migration 15 marks what was retried.
- 2026-12-24, T01. The npm package `@helico-tech/cicada` exists in `typescript/`, with the wire types generated from
  `docs/openapi.json`; the gate checks it.
- 2026-12-24, A06. The node-down monitor reports a node only after a second clear look, so a store outage no longer
  reports every node; a topic created with subscribers drops the deleted ones.
- 2026-12-24, A15. A delete of a tree of 40,000 actors takes about half a second on PostgreSQL and no longer one round
  trip or more per actor.
- 2026-12-24, gate with E2E on `dcf50744` (A09, A05, A11, A01, T01, A06, A15 since the last): red on one script test,
  `test_term_while_reading_tool_versions_leaves_the_record_unusable`, which passes 6 of 6 alone on that commit (A17).
  Nothing after the script tests ran.
- 2026-12-24, A10. An agent run's door takes a place before it reads a request's body, gets 512 MiB by default, and
  counts a request from its start; users rebuild the door's image.
- 2026-12-24, A12. A node started with `--no-auth` refuses requests that come from a web page, on the API and the
  host's routes; `--allowed-hosts` names other hosts, and `HttpContext::refuse_web_pages` gives the check to a host's
  routes.
- 2026-12-24, A02. A node sweeps old records when it starts; a turn whose task panics stops renewing its lease, so
  another node takes the actor; a test may advance the time by days with a ticking actor.
- 2026-12-24, A16. A cancelled flow run ends even when its pool has not handled its request yet, with the pool full or
  paused: the cleanup sends the new `Withdraw`, which is always answered. Both pool contracts are version 2.
- 2026-12-24, T02. The TypeScript client `Cicada`: actors, messages, outcomes, listings with `for await`, typed
  errors, `sendAndWait`, `waitState` and the change stream, with 64-bit integers kept whole.
- 2026-12-24, gate with E2E on `af2275d5` (the same seven tasks as the run before): red by a collision, not by the code.
  The script tests, the format check, clippy, the workspace tests, the feature builds and the other full checks pass, for
  the first time on this machine. E2E: 106 passed, 3 failed (a node killed, a store outage, a cluster restart): the E2E
  run of L03's builder ended in the middle and removed the shared stack `cicada-rs-e2e` (A20). Nothing in the batch is
  broken, so landing goes on. Until A20 lands, builders and reviewers run no E2E while the gate runs.
- 2026-12-24, L03. The agent catalog has a `door` section of its own, so a host without an LLM can give its command
  runs egress; the old keys under `llm` fail with the place they moved to.
- 2026-12-24, gate with E2E on `91495a95` (A10, A12, A02, A16, T02 since the last): red on the script test of A17 again,
  `test_term_while_reading_tool_versions_leaves_the_record_unusable`, this time in the case `full`; the script tests took
  385 s beside three builders and two reviewers. Nothing after them ran. The test failed the same way on `dcf50744`, so
  the batch is not at fault. The next gate waits for A17.
- 2026-12-24, T03. `cicada-ts gen` writes TypeScript types from a node's contracts or a folder of snapshots, so the
  client checks an actor's messages and state as you type.
- 2026-12-24, D03. Without a named server the operator commands use the node on `127.0.0.1:8080`; `send --wait` prints
  how the message ended, and `send --create` creates the actor first.
- 2026-12-24, A20. Two E2E runs on one machine no longer break each other: the second waits, at most 30 minutes, and
  names the run that it waits for. Users see no change.
- 2026-12-24, A03. A message kept with `Keep::Last` no longer slows its actor down over the week, one quiet actor's
  outcomes are listed from an index (migration 16), and a cancelled SQLite read ends its snapshot, so the write-ahead
  log stays small.
- 2026-12-24, F03. A flow can catch a step's error: `step.run` returns it once the retries are used up or at once when
  it is permanent, and a replay takes the same branch. The contract of every flow changes.
- 2026-12-24, A17. The gate no longer leaves a running command behind when a signal comes just as it starts one; that
  fault, not the load, was what made its script tests red. Users see no change.
- 2026-12-24, gate with E2E on `0ea5500c` (A10, A12, A02, A16, T02, L03, T03, D03, A20, A03, F03, A17 since `af2275d5`):
  red on one test of the door, `a_door_that_is_killed_leaves_the_start_value_of_a_request_under_way`, "the door never
  became ready". The script tests, the format check, clippy and the tests of the crates before `cicada-sandbox` pass;
  what comes after it did not run. The likely cause is a race for a free port in a test helper older than the batch
  (A22). Nothing lands until a gate is green or that is proven.
- 2026-12-24, gate with E2E on `4bcb34ce` (the same twelve tasks): red on one of the 2,024 tests of `cicada`,
  `control_a_pause_a_resume_and_a_purge_by_a_commit_…` on PostgreSQL: "unexpected response from SSLRequest: 0x00" when it
  connected. PostgreSQL's log has nothing at that time and 13 of 500 connections were in use, so the port that Colima
  forwards is the likely cause. The script tests, the format check and clippy pass; the rest did not run.
- 2026-12-24, A18. A sweep works in parts of at most 5,000 records, so a store with a large backlog gets cleaned up
  instead of failing at PostgreSQL's 30 s limit, and commits get their turn between the parts.
- 2026-12-24, F05. A flow runs steps side by side: `step.all` for a list of calls and `step.both` for two of different
  types; what succeeded is saved and only the rest is tried again.
- 2026-12-24, T04. Actors can be written in TypeScript: `defineActor` and a `Worker` that leases their turns from a
  node over HTTP; the referee passes it on W1 to W12.
- 2026-12-24, A22. The agent sandbox's door prints the address it listens on, so it can run on port 0; its tests use
  that and no longer race for a free port, which had made a gate red.
- 2026-12-24, gate with E2E on `48f7ea07`: green, the first of this session: all full checks, and E2E 109 passed, 0
  failed, in 17 minutes on a machine without builders. It covers everything landed up to A22. Tasks start again.
- 2026-12-24, T12. The TypeScript worker runs 16 turns side by side by default, and a stop gives the running ones 30
  seconds to end.
- 2026-12-24, A08. Folders count in the limits of a copy out of a container, and a container job checks that a
  container is its own before it adopts it, reads its progress, collects, stops or removes it.
- 2026-12-24, T05. An actor in TypeScript is written once: `t` gives its schema, check and types, the handler changes
  `turn.state` in place, and `testTurn` runs one turn in a test without a node.
- 2026-12-24, T11. A release carries the TypeScript package as a file that `npm install` takes, built from the tag
  with the same bytes every time.
- 2026-12-24, A25. Small repairs to the TypeScript package: a handler that throws something odd ends its turn as
  failed, a worker logs at once why it stops, and an answer with broken text is an error.
- 2026-12-24, A29. Corrections in the operations, app and upgrade guides, and a test that keeps a stray file out of
  the TypeScript package before a release.
- 2026-12-24, A31. The TypeScript package refuses broken text in the change stream too, and a worker says at once why
  a batch of turns was wrong.
- 2026-12-24, A27. Small repairs for containers and agent runs: a trust file that cannot be written counts as the
  runner's own failure, and the hint for a moved catalog key names only keys that are valid.
- 2026-12-24, A23. For who works on Cicada: the conformance suite on the real clock holds on a busy machine, as a case
  that ran later than it may runs again with a longer tick; a case that races never does.
- 2026-12-24, gate with E2E on `981efe35`: green in 16 minutes, beside two builders and a reviewer: all full checks, and
  E2E 110 passed, 0 failed. It covers T12, A08, T05, T11, A25, A29 and A31. With A23 landed, a gate no longer waits for
  a quiet machine, and builders start while one runs.
- 2026-12-24, F08. `FlowRuns` lists flows by name, so a node shows the runs of flows that a worker in another process
  or language hosts.
- 2026-12-24, F01. Starting a flow gives a handle with `status`, `result(timeout)` and `cancel`, the same on a node
  and with only the HTTP client.
- 2026-12-24, A30. One broken answer when a test connects to PostgreSQL no longer fails the run: the tests of the core
  connect again, a wrong password still fails at once.
- 2026-12-24, C01. `DockerRuntime::new()` never fails, so a node starts without Docker; an ended container goes by
  itself once its log and outputs are safe; a long pull no longer hangs the job.
- 2026-12-24, F04. A flow waits for a named signal from outside, with or without a time limit, so a human approval
  needs no actor of its own.
- 2026-12-24, gate with E2E on `94a1ea88`: green in 20 minutes, beside three builders: all full checks, and E2E 110
  passed, 0 failed. It covers A27, A23, F08, F01 and A30. Its Docker part waited for the E2E run of C01's builder, as
  two E2E runs use the same container names and nothing keeps them apart: a builder runs no E2E while a gate runs.
- 2026-12-24, D01. A node logs one line for each failed turn by default, with the actor, the message and the reason;
  `--turn-log off` or `quiet_turns()` turns it off.
- 2026-12-24, C03. A container job whose step hangs or is cut off at its time limit ends `failed` with the reason,
  where it used to wait for ever.
- 2026-12-24, A32. The architecture has a section per crate and per ready-made actor in place of table rows of up to
  13,556 characters, so tasks in different crates no longer conflict there.
- 2026-12-24, D02. `myapp dev` starts a node for one developer with no setting: its own store in `.cicada`, no tokens,
  and a changed contract that replaces the stored one; `--reset` starts empty.
- 2026-12-24, A33. Every warning of the container actor is one line, and it warns whenever it gives up, also when
  files were left out of an end.
- 2026-12-24, gate with E2E on `c8f6fc2e`: green in 35 minutes: all full checks, and E2E 110 passed, 0 failed. It covers
  C01, F04, D01, C03 and A32. Building the sample's image took 821 s of it, against 76 s the time before, as two other
  loads ran in the Docker VM (see For the owner).
- 2026-12-24, A24. A sweep that has nothing to strip takes about 1 ms on a store with a million old records, where it
  took up to 378 ms on PostgreSQL and 1.3 s on SQLite (migration 17).
- 2026-12-24, A34. The gate checks that the shared Docker VM has 3 GB free before its Docker tests, the sample's image
  builds with 1.6 GB in place of 2.4, and builders and reviewers keep large loads out of the VM.
- 2026-12-24, F06. A flow step takes any error type, so a call of a service needs no `map_err`; a step can have a
  retry policy of its own; a retry policy is made without a `Result`.
- 2026-12-24, A26. Small leftovers of the flows and the ready-made actors: the handle of a run reads once more at its
  deadline, the guide names what loses a poll, and four behaviours have a test they lacked.
- 2026-12-24, gate with E2E on `ea2003df`: green in 22 minutes, beside three builders: all full checks, and E2E 110
  passed, 0 failed. It covers D02, A33, A24, A34 and F06.
- 2026-12-24, A21. The newest outcomes come first on request: `order=desc` over HTTP, `--desc` on the command line,
  `outcomes_newest_first` in Rust; the terminal UI shows the latest outcomes of a busy actor, not its oldest thousand
  (ADR 0115).
- 2026-12-24, A35. The outcomes of exactly one actor: `GET /outcomes?address=`, `get outcomes --address`, and in Rust
  one `OutcomesQuery` in place of five arguments; the terminal UI reads one page for them (ADR 0117).
- 2026-12-24, C02. A container in one call: `step.container("scan", Run::image("alpine:3").cmd(["echo", "hello"]))` in
  a flow and `containers.run(..)` in host code, over the ready-made job `cicada.container`; a cancelled run stops its
  containers by itself (`Target::on_cancel`, ADR 0116).
- 2026-12-24, D04. A worker, in Rust or TypeScript, that changed its contract while developing registers it at the
  same version on a `dev` node; against `serve` it is refused as before (ADR 0114).
- 2026-12-24, C04. `containers.run` deletes its actor once the container is gone, and `ActorCalls` can delete an
  actor, in a node, a client and a worker.
- 2026-12-24, gate with E2E on `4df249b8`: green in 21 minutes, beside two builders: all full checks, and E2E 110
  passed, 0 failed. It covers A26, A21, A35, C02 and D04.
- 2026-12-24, A36. The gate runs the TypeScript tests against a real node, with `serve` and with `dev`, and fails when
  one is skipped.
- 2026-12-24, A37. `containers.run` tries its delete again while the node does not answer, its warnings say what is
  true, the guide says how to find what a dropped call left, and the agent image builds with two jobs.
- 2026-12-25, A38. Small leftovers of the loop and its scripts: an agent stops only processes it started, and the
  TypeScript checks run whatever settings of an old node the shell has.
- 2026-12-25, gate with E2E on `d8553f2c`: green in 30 minutes, beside one builder: all full checks, and E2E 110 passed,
  0 failed. It covers C04, A36, A37 and A38. Its Docker tests first waited for memory, as another project built an image.
- 2026-12-25, K02. Host code waits for a result without a loop of its own: `send_and_wait`, `wait_outcome` and
  `wait_state`, the same on a node and on a client, each with one deadline.
- 2026-12-25, K04. Three macros replace the derive lists of a small actor: `#[cicada::actor_ref]`,
  `#[cicada::message]` and `#[cicada::state]`, with the same contract as by hand and errors that say what to write; a
  crate needs no `serde` or `schemars` of its own (ADR 0120).
- 2026-12-25, K06. A duration in a request may be `"5m"`, `"PT5M"` or whole milliseconds, as the schemas say, and
  `send --delay 5s` works too.
- 2026-12-25, L01. During a rolling upgrade an old node takes what only the new version of a type knows: once its
  contract is replaced, it checks a create or a send like a node without the type (ADR 0121).
- 2026-12-25, L02. A projection never keeps a row of a deleted actor for one created again at the same address,
  whatever the clock says (migration 18).
- 2026-12-25, gate with E2E on `9aa09dc2`: green in 21 minutes, beside two builders: all full checks, and E2E 110 passed,
  0 failed. It covers K02, K04, K06, L01 and L02.
- 2026-12-25, A40. Small leftovers of the app and HTTP: a timed-out `send --wait -o json` names the last attempt's
  error, the terminal UI says when a list stops at 1,000 rows, and the client refuses an answer that is not UTF-8.
- 2026-12-25, A39. Small leftovers of the core: a message variant that serde cannot write is refused at the start of a
  node and not at its first send, `1000.0` is a whole number of milliseconds, and tests that failed on a busy machine
  have room.
- 2026-12-25, gate with E2E on `bdd8434e`: green in 18 minutes: all full checks, and E2E 110 passed, 0 failed. It covers
  A40 and A39. The loop stops here: every task that is left waits for an answer under For the owner.
- 2026-12-25, F07. A failed run can be retried from the step that failed, from a node, a client or a message; what
  succeeded before is kept, and a run that cannot be retried says why.
- 2026-12-25, K01. A type may name its first state with `create_on_send()`; a message to an actor that does not exist
  then creates it, in one transaction, from Rust, HTTP, the command line and TypeScript (ADR 0118).
- 2026-12-25, F10. One retry of a flow reaches the child run that failed, also a child of a child: only the step that
  failed is called again, and a child that cannot be retried says why.
- 2026-12-25, K03. A type may say with `fn retry()`, in TypeScript `retry`, that its failed messages are tried again;
  a sender's own policy still wins (ADR 0119, G6).
- 2026-12-25, gate with E2E on `dd6a5f5d`: green in 19 minutes, beside one builder: all full checks, and E2E 110 passed,
  0 failed. It covers F07, K01, F10 and K03. The first gate on the Docker VM with 16 GB; it did not wait for memory.
- 2026-12-25, F09. The rules of the flow engine are data: 387 cases in `fixtures/flows.json`, each one turn of a flow,
  which Rust runs and an engine in another language can run (`docs/flow-cases.md`).
- 2026-12-25, F02. Flow runs over HTTP and on the command line: `.routes(cicada_actors::flow_routes)` in the app, then
  `run TYPE/KEY --input JSON --wait`, `get run`, `signal run`, `cancel run` and `retry run`; a `worker` token is
  enough (ADR 0122).
- 2026-12-25, T06. Durable flows in TypeScript: `defineFlow` with `run(step, input)`, hosted by the worker with
  `flows: [..]`; the engine passes all 387 shared cases, and a node cannot tell its runs from those of a Rust flow.
- 2026-12-25, S01. A node that needs no Rust: `cicada-server`, as a binary and an image with compose files for SQLite
  and PostgreSQL. It hosts the ready-made actors, runs containers, and serves the flow routes; a TypeScript worker
  brings the rest.
- 2026-12-25, T08. The TypeScript client starts, reads, signals, cancels and retries a flow run, and waits for its
  end, typed by the flow: `cicada.flow(signUp, "ada").start(…)`, `.result()`. The first task built by Sonnet; two
  rounds of fixes, the last on Opus.
- 2026-12-25, gate with E2E on `8203ede8` (F09, F02, T06, S01): red twice, neither time on the batch. The first run
  compiled with two copies of `rustc` (see Machine). The second failed on one of 2,174 tests of `cicada`,
  `projections_a_write_against_a_completion_leaves_no_lower_row` on PostgreSQL: "unexpected response from SSLRequest:
  0x00", the fault of the forwarded port, on a connection that A30 does not cover. A41 does; the gate runs again.
- 2026-12-25, A41. A call on an open PostgreSQL store tries again, briefly, when a new connection of its pool gets a
  broken answer or none; one such answer had made two gates red.
- 2026-12-25, gate with E2E on `869c0368` (F09, F02, T06, S01, T08): green, all full checks, and E2E 114 passed, 0 failed,
  in 24 minutes with three builders beside it.
- 2026-12-25, K07. **BREAKING.** A typed `send`, `create` or `watch` on `ActorSystem` that is refused is an error
  (`ActorApiError`) that names the actor and the cure, so `?` is enough; before, a message to an absent actor was an
  `Ok` that was easy to miss. The raw calls keep their result enums, now `#[must_use]`.
- 2026-12-25, T09. The TypeScript testing kit: `testFlow` runs a flow on scripted steps and a clock the test moves,
  and `startDevNode` gives a test a real node on a free port that is gone afterwards. Built by Sonnet, the last round
  on Opus.
- 2026-12-25, A07. A container that prints a lot no longer blocks its own end: the log is stored up to a cap, the end
  says whether it was cut, and the container is removed. Six review rounds; the last sentence of the guide was checked
  by the loop.
- 2026-12-25, T07. A TypeScript flow runs a container (`step.container`), takes and gives back permits and places, and
  starts Rust flows as children, as Rust flows start its; `testFlow` scripts these steps too. Built by Sonnet, two
  rounds.
- 2026-12-25, gate with E2E on `5c5af753` (A41, K07, T09, A07): all full checks green; the E2E run failed from 14:06 on,
  as Docker could not be reached any more (see Machine). Every class before that passed. It runs again.
- 2026-12-25, gate on `56b0347c` (the same four and T07): red on `a_worker_handles_a_message_on_postgres` of
  `cicada-app`, which had passed earlier in the same run: PostgreSQL could not be reached. Colima was restarted at 14:47,
  not by the loop, but `lazydocker` stayed open and filled the new tunnel in about 15 minutes. The next run waits until it is closed.
- 2026-12-25, T10. a TypeScript quickstart that runs from the packed package, a guide that works from top to bottom
  with its limits in one place, and routes to both from the skill; a flow that fails outside a step names its failed
  step as Rust does. Two review rounds; its E2E class passed (5 of 5) before landing.
- 2026-12-25, K05. one dependency line: `cicada` with features holds every crate, the core is `cicada-core`, and old
  lines keep working. The log targets of the core changed (`cicada_core::…`). Two review rounds; all tests passed with
  PostgreSQL after the rebase.
- 2026-12-25, X01. a Rust quickstart, a ten-minute tutorial with the output of every command, and a README whose first
  screen is what Cicada is, the program and how to run it. Two review rounds; two reviewers followed the tutorial
  outside the repository.
- 2026-12-25, gate on `22608617` (A41, K07, T09, A07, T07, T10 and K05): green, the full checks and E2E with 119 passed
  and 0 failed. `lazydocker` was still open, but its connections had dropped to about 140.
- 2026-12-25: every task of the list is done or dropped. The last gate runs on X01.
- 2026-12-25, last gate on `b1f8fee6` (all tasks, X01 included): green, the full checks and E2E with 119 passed and 0
  failed. The loop stops here: nothing is left to start, nothing is blocked. The push, the release of 0.41.0 and the
  names in these notes wait for the owner.
- 2026-12-25, release 0.41.0: published from `4c56f987`, with green full checks and E2E with 119 passed. The first E2E run
  on that commit failed, as `lazydocker` had filled the Docker tunnel once more; the loop stopped it on the owner's word,
  and the tunnel was free at once, without a restart of Colima. A new Rust project with the one line builds from the tag,
  and the npm package of the release installs. The pins of the guides name 0.41.0 now.
- 2026-12-26, P03. version 0.42.0 is open in every place that holds a version. One review round.
- 2026-12-26, M02. `cicada get workers` and `cicada get worker ID` show the workers over HTTP with their types and
  running turns, and the terminal UI has a table and a screen for them. One review round.
- 2026-12-26, M01. the TypeScript client has a method for every route but the lease routes and the registration of a
  type: nodes, workers, running turns, projections with their change stream, watches, stats and the bulk calls. A
  test compares it with the OpenAPI document. Two review rounds.
- 2026-12-26, M18. a container job that is made again under its key starts with an empty log and no old files, also
  when it is stopped before it has a container; `ContainerJob::CLEAR_STORE` turns this off. Two review rounds.
- 2026-12-26, M06. a projection may find its types by their contract (`takes`), also types that only a worker over
  HTTP hosts; rows can be filtered by several values and by label or parent, and counted per group. One review
  round.
- 2026-12-26, M24. the log archiver copies the log of a container that was made again under its name while it runs,
  and late lines of the old container do not get into the new log. Two review rounds.
- 2026-12-26, M25. a screen that follows a projection also hears of a deleted actor whose type the projection does
  not take any more; a type that cannot be read is warned about once. One review round.
- 2026-12-26, gate on `8b9b796a` (P03, M01, M02, M06, M18): the full checks green. E2E red in its first class, on
  `node-1 healthy`: the node ran, but Colima no longer forwards new ports (see Machine). Not the batch's doing; it
  runs again with the workaround.
- 2026-12-26, gate on `4756ca19` (with M24 and M25): stopped at the script tests, at
  `test_an_interrupted_typescript_check_stops_its_node`, which needs `pkill`: the Mac's own services fail (see For the
  owner). No finding about the batch. The last green full checks are those of `8b9b796a`; no E2E run is green since
  0.41.0.
- 2026-12-26, M03. a node serves one OpenAPI document of all its routes, those of flows and of the host too, and the
  scope of a token follows from it. `docs/openapi-flows.json` is gone. Two review rounds. Third task without a green
  gate.
- 2026-12-26, gate with E2E on `c5441b40` (P03, M01, M02, M06, M18, M24, M25 and M03): green, the full checks and E2E,
  beside the port forwarding helper.
- 2026-12-26, M04. a token may have the scope `read`, which reads everything and changes nothing, more scopes at
  once and a name; each request that needs `operator` and changes something leaves one log line with that name, also
  when its client went away. Two review rounds with several reviewers.
- 2026-12-26, M05. `GET /node` says what the node is, which operations it serves and what the token of the caller
  may do, without a read of the store; `GET /nodes` shows the settings of every node. In TypeScript `cicada.node()`.
  One review round and a check of its last fix.
- 2026-12-26, M07. `GET /flows` lists the runs of every flow, also those of workers over HTTP, by type, status,
  label, parent and end, with counts and types beside it; `cicada get runs` and `cicada.flows.list` show them.
  `FlowRuns` takes no names any more and `CICADA_FLOWS` is gone. Two review rounds.
- 2026-12-26, M10. The permits and the placement say since when a request waits and since when it holds,
  `DiscardAll` clears the dead letters, all or those before a time, and `@helico-tech/cicada/actors` holds the
  references and types of the ready-made actors. Two review rounds.
- 2026-12-26, M11. `GET /outcomes` and `GET /messages` find failures that nobody retried, by error text, node, type
  and correlation id, and messages that are overdue; an outcome and a running turn say which node or worker ran it
  and since when. Three review rounds, one at 1,000,000 outcomes, and a check of the last text.
- 2026-12-26, gate with E2E on `8a439389`: green, full checks and E2E (M04, M05, M07, M10 and M11).
- 2026-12-26, M26. Every listing and count on PostgreSQL is planned with its values, so it stays as fast after many
  calls as at the first. The store needs PostgreSQL 12 or later and refuses an older server before it changes
  anything. Two review rounds.
- 2026-12-26, M19. `GET /containers` lists the container jobs of every type, and `GET /containers/{type}/{key}` says
  where one stands, how it ended and where its log is; `cicada get containers` and `cicada.containers` show them,
  and the stock server has them. Three review rounds.
- 2026-12-26, M08. `GET /flows/{type}/{key}` says which steps a run has and why it does not go on, `GET
  /flows?stuck=true` finds such runs, and a retry moves them on, a child with its waiting parent too; `labels` at
  the start; `cicada get run` and `cicada.flow` show it. Three review rounds and a check of the last text.
- 2026-12-26, M27. A retried or redriven message keeps its sender, so a flow takes the reply of its child after a
  retry; no route and no worker can choose a sender. Three review rounds.
- 2026-12-26, T14. The test of an interrupted TypeScript check has no race any more; it had turned the gate on
  `a07f1479` red once. One review round.
- 2026-12-26, gate with E2E on `c02c66b3`: green, full checks and E2E (M26, M19, M08 and M27). The run before it, on
  `a07f1479`, was red by the race that T14 mended.
- 2026-12-26, M12. `POST /messages/bulk-dismiss` marks failures as seen, and `bulk-retry` takes the filters of the
  list of outcomes, so the list is the dry run; a redrive marks its failure too. `cicada dismiss`, `cicada retry
  messages` and the TypeScript methods follow. Two review rounds.
- 2026-12-26, M09. `POST /flows/bulk-cancel` and `POST /flows/bulk-retry` act on the runs that the list shows with
  the same filters, up to 1000 a call; `endedUntil` bounds a retry. `cicada cancel runs`, `cicada retry runs` and
  the TypeScript and Rust clients follow. A call stops after about 5 s, also the bulk retry of messages. Three
  review rounds.
- 2026-12-26, M13. `GET /stats` counts per type: actors, paused, running, waiting, due, failed and still open; `GET
  /actors?paused=true`; the stored projections that no node declares. `cicada stats`, the terminal UI and both
  clients show them. Schema 26. Two review rounds.
- 2026-12-27, T15. The random fault test no longer fails when a turn that was claimed before a restart starts after
  it: the check was wrong, the runtime right. The check now also refuses overlaps that it missed before. Found in
  the review of M13; one review round.
- 2026-12-27, gate with E2E on `4d4b4c5b` (T14, M12, M09, M13 and T15): full checks green, E2E red with 118 of 119:
  `out_of_memory_is_failed`. Not from the batch, which changed nothing of containers: Docker says a moment late that a
  container ran out of memory. T16 mends it; the E2E run is started again.
- 2026-12-27, gate with E2E on `8a939c1b`: green (T14, M12, M09, M13 and T15); the full checks are those of `4d4b4c5b`.
- 2026-12-27, M20. The log of a container job over HTTP, live and stored, by pages and as a stream that goes on
  after a lost connection, also on another node: `GET …/log` and `…/log/stream`, `cicada logs [-f] [--tail N]`,
  `cicada.containers.log` and `.followLog`. The transcript of agent runs uses the same reader. Three review rounds.
- 2026-12-27, T16. A container that ran out of memory always ends as `out of memory`, and no longer now and then as
  a bare code 137: Docker says it a moment after the exit, so Cicada looks again for up to a second. Found by the
  gate; one review round.
- 2026-12-27, M14. Each worker over HTTP says what it is (label, host, runtime, versions, concurrency), and the API
  shows it with the turns it runs now: `GET /workers/{worker}`, `cicada get workers`, the terminal UI,
  `cicada.workers`. Schema 27; upgrade nodes before workers. One review round, then text.
- 2026-12-27, M15. A whole type can be paused, also for actors that are created later: `POST /types/{name}/pause`
  and `/resume`, `cicada pause type`, both clients. Once the pause has answered, no turn of the type starts, on
  every store. Schema 28; S8 says it. Three review rounds.
- 2026-12-27, M21. The stored files of a container job over HTTP, as a list and as a download that is streamed and
  never runs in a browser: `GET …/files` and `…/files/content`, `cicada get files`, `cicada download`, both clients.
  An end after a failed collection counts what was stored. Three review rounds.
- 2026-12-27, gate with E2E on `a0bde003`: green, full checks and E2E (M20, T16, M14, M15 and M21).
- 2026-12-27, T17. On PostgreSQL a deploy with a changed contract gets through while actors of that type are created
  without a gap: with 64 senders every such start failed after 30 s, and now it takes about 0.1 s. Found in the
  review of M15; three review rounds.
- 2026-12-27, M16. An operator repairs the state of an actor that no longer decodes, and it keeps its mailbox,
  children and parent: `PUT /actors/{type}/{key}/state` with the version that was read, `cicada replace state`, both
  clients, with a recipe in the operations guide (ADR 0143). One review round of three lenses; the last fixes were
  text, read by the loop.
- 2026-12-27, M22. The stock server keeps the logs and files of containers: in its volume in the image, or in a
  folder or an S3 bucket with `CICADA_OUTPUTS`, for 30 days. A request to `cicada.container`, also from a TypeScript
  flow, names the folder whose files are kept (ADR 0142). Three review rounds.
- 2026-12-27, M17. Pause, resume and delete many actors in one call, by address or by prefix and labels, at most
  1000: `POST /actors/bulk-pause`, `/bulk-resume` and `/bulk-delete`, `cicada pause|resume|delete actors`, both
  clients (ADR 0144). An empty selection is refused, and a yes deletes what was shown. Two review rounds.
- 2026-12-27, M23. The management API as a whole: one section of the HTTP guide for who builds a UI or a script, and
  `typescript/examples/dashboard/`, a script that shows runs, open failures, workers and the log of a running
  container with a `read` token. All 71 operations of the design that are not held are served. Two review rounds.
- 2026-12-27, gate on `66f5f1e5` (T17, M16, M22, M17 and M23): red. One test in `crates/cicada-app/tests/flow_routes.rs` hangs on
  500 ms; under load it fails on `a0bde003`, before the batch, too. T19 mends the test; the E2E checks did not run.
- 2026-12-27, T18. The upgrade to 0.42.0 was followed on the examples of 0.41.0 and on databases that a 0.41.0
  server wrote, on SQLite and PostgreSQL; its section is complete and in the order in which a reader acts. One
  review round; the last fixes were text, read by the loop.
- 2026-12-27, T19. The default pool on PostgreSQL counts the lists that a node keeps, so the stock server no longer
  warns at its start; the tests of the flow commands wait on conditions and no longer on the clock. One review
  round; the last fixes were text, read by the loop.
- 2026-12-27, gate with E2E on `bfec669d`: green, full checks and E2E (T17, M16, M22, M17, M23, T18 and T19).
- 2026-12-27, **0.42.0 released** on the owner's yes: `main` pushed to `bfec669d`, tag `v0.42.0`, the GitHub release with
  the skill, the fixtures and the TypeScript package. The guides name 0.42.0 in a commit after it, not pushed yet.
- 2026-12-27, P04. Version 0.42.1 is open.
- 2026-12-27, T13. Bun 1.5.0 or later runs the TypeScript package: workers, flows, tests and compiled programs, and
  the gate checks it. A worker keeps its lease calls out of the limit of 256 requests of Bun.
- 2026-12-27, `e803e2a8` (the guides name 0.42.0) pushed to `main` on the owner's word.
- 2026-12-27, gate with E2E on `f8ae0d5f`: green, full checks and E2E (P04 and T13). 0.42.1 waits for the owner's yes.
- 2026-12-27, the proof of agent runs in the stock server started, on the local branch `proof/agent-runs`: not a task, not
  merged, not pushed.
- 2026-12-27, the proof of agent runs in the stock server passed, on `proof/agent-runs` (`e24a4f27`, local): `serve` without
  Docker, a runner over HTTP with Docker, the catalog and the secrets, on SQLite with a shared folder. Bun and a
  TypeScript flow start, read and cancel a run; a kill of the runner or the server (3 times each) gives one container and
  one end. 51 lines of wiring. It found N02. Missing for the real change: a live log, the cost of a cancelled run, tokens
  limited to types (N01), and what the proof left out: Linux, PostgreSQL, Claude Code with a key.
- 2026-12-27, **0.42.1 released** on the owner's yes: Bun. `main` and `v0.42.1` at `4f8b1dc5`, three assets; the package
  installs and loads on Bun. The guides name it in a commit after it, not pushed yet.
- 2026-12-27, P05. Version 0.43.0 is open.
- 2026-12-27, N01. A worker token can be limited to actor types: `hosts=` and `calls=` on its line, in the tokens
  file and in the variables of the stock server (ADR 0146). BREAKING: a token in such a variable holds no space.
- 2026-12-27, N02. A container whose secret files never arrived, as its node died between the start and the write,
  is made again, at most 5 times: Docker shows that its command never ran (ADR 0147). An agent run survives a kill
  while its door starts.
- 2026-12-27, gate with E2E on `22b673fd` (P05, N01, N02): green, 35 minutes.
- 2026-12-27, P06. The documents say that the repository is public: Cargo, the TypeScript package, the skills and
  the plugin install without an account. npm 12 needs `allow-remote=root` for a package by URL.
- 2026-12-27, N03. The stock server hosts agent runs from a catalog file in `CICADA_AGENTS`; a runner with Docker
  shares its folder of outputs with a node that has none (ADR 0148). A container whose start was cut off is started
  again. BREAKING: `worker --server` uses `CICADA_OUTPUTS`, and only a node removes old outputs.
- 2026-12-27, gate with E2E on `8f940514` (P06, N03): green, 25 minutes.
- 2026-12-27, N04. An app that knows only the key of an agent run reads its transcript while it goes on, some 4
  seconds late with a runner of its own, lists and downloads its files, and stops it with a `RunEnd` (ADR 0149).
  BREAKING: `AgentRuns::transcript_router` is `AgentRuns::routes`.
- 2026-12-27, N05. `cicada.agentRun(key)` in the TypeScript package starts an agent run, follows its transcript over
  breaks and restarts, stops it, and lists and downloads its files.
- 2026-12-27, N07. A stop, a remove or a cancel while the image of a container is pulled starts no command: after a
  second or more of preparation the start is a turn of its own.
- 2026-12-27, gate with E2E on `04a39827` (N04, N05, N07): the full checks green, E2E red at the build of the server's
  image. Not the landed code: the build cache that all working copies share gave it a crate of the branch `task/N06`.
  N09 mends that, and the gate runs again after it.
- 2026-12-27, N06. `RunEnd.countsIncomplete` when the counts of a run can be too low; only the models that a run
  names pass its door; a catalog can keep no thoughts (ADR 0150). BREAKING: other models go in `harness.models`;
  build the agent and door images again.
- 2026-12-27, N09. An image is built from its own sources: two versions that are built on one machine no longer mix
  in the shared cache.
- 2026-12-27, N08. Many people can read one transcript or log at once: 100 readers of an ended run take 7 MB instead
  of 3 GB, and those of a long log catch up in 3 seconds instead of 3 minutes.
- 2026-12-28, gate with E2E on `803c1de6` (N04 to N07, N09): green, 35 minutes. N08 landed while it ran.
- 2026-12-28, gate with E2E on `92a0e589`, with all of phase 10: green, 32 minutes. 0.43.0 waits for the owner's yes.
- 2026-12-28, **0.43.0 released** on the owner's yes: agent runs in the stock server, limited tokens, `cicada.agentRun`.
  `main` and `v0.43.0` at `c32d0ecd`, three assets, all downloaded without an account. The guides name 0.43.0; that commit
  is local. `images/agent/Dockerfile:9` still names 0.36.0 in a comment: a change there needs the full gate, so it goes
  with the next task that touches the images.
- 2026-12-29, phase 11. The owner approved three internal refactors. R01 moves journal interpretation to the run;
  R02 moves stored-prefix construction to the output store. They may start together. R03 follows R01 and keeps the
  difference between direct Rust reads and HTTP runtime access. Keep the existing wire, TypeScript client, persisted
  data and retention policy. The briefs record the design; no new ADR or release requested.
- 2026-12-29, P07. Version 0.43.1 is open for development. Installation pins stay at 0.43.0.
- 2026-12-29, R01. Stop, files and transcript now read the same facts about a run without changing their answers.
- 2026-12-29, R02. Cleanup uses the output store's naming rule, including for prefixes longer than 64 characters.
- 2026-12-29, R03. Transcript setup decides whether HTTP reads can use the runtime. Direct Rust reads are unchanged.
- 2026-12-29, gate on `7b26a3c8` (P07, R01–R03). Full checks passed. All 137 Docker E2E tests passed, including the TypeScript app that follows, stops and reads agent runs.
