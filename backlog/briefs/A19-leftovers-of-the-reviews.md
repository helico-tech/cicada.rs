# A19 — Small leftovers of the reviews of phase 1

Source: the notes of the reviewers, 2026-12-24. Each is a sentence or a comment, none was worth a review round of its
own. Line numbers are those of the day: search for the text.

## Change

Prose that promises too much or contradicts itself:

1. `docs/operations.md:449`: after a store outage, a node can still be reported when its heartbeat misses the monitor's
   next sample. "that heartbeat again before the next sample".
2. `docs/operations.md:30` says to use `--no-auth` never beyond loopback; `docs/guide/app.md:332` allows it on a trusted
   network, and its example does. The rule: on a trusted network, never where others can reach it.
3. `docs/operations.md:487`: a 403 can now also mean a name that `--allowed-hosts` lacks.
4. `docs/operations.md:341`: after `docker image prune -a`, an image built only on the host cannot start with the pull
   policy `ifMissing` either.
5. `docs/guide/app.md:356` and the help of `--max-body`: the limit covers the API's routes, not one a host adds with
   `App::http`. Regenerate `docs/reference/cli.md`.
6. `docs/guide/agents.md:162`: a program that clones a work-tree mount itself also needs `<mount>/.git` in
   `safe.directory`.
7. `docs/guide/agents.md`: the door's 512 MiB hold with the few worker threads its CPU limit gives; a host that sets a
   high `cpuMillis` may need more.
8. `docs/guide/containers.md`: "A job without a `VERSION` keeps its hash" holds while `CONTAINER_VERSION` stays as it is.
9. `docs/how-to/upgrading.md`, 0.41.0: `SELECT count(*) FROM outcomes` needs the schema in front when
   `PostgresOptions::schema` is set.
10. ADR 0058 says a grant notice that fails before its delivery frees the permit; A05 changed that. Give it the note
    that ADR 0103 and ADR 0054 got.
11. The changelog entry of A11: a host that colours its own error text now sees the codes.
12. The doc comment of `Publish` in `crates/cicada-actors/src/topic.rs`: it sets the topic's watch on itself too.
    Regenerate the contract descriptions.

Comments that are wrong or unreadable:

13. `crates/cicada-app/src/node.rs`, `routes`: 202 columns and garbled.
14. `crates/cicada-sandbox/src/changes.rs:4` and `:38`: `HOME` is not empty after `clone`.
15. `crates/cicada/src/store/postgres/store.rs`, `TREE_PART`: it bounds the actors of a part, not their messages.
16. `crates/cicada-containers/src/actor/mod.rs:59` and `:65`: version notes (0.22.1, 0.34.0) in doc comments.
17. Lines over 120 columns that rustfmt leaves: `crates/cicada-actors/src/flow.rs:3914`, `topic.rs:176`,
    `tests/node_down.rs:2`, `examples/src/node_down.rs:5`, `crates/cicada/src/tests/postgres/store.rs:490`,
    `docs/guide/http.md:251`, `scripts/release-check.sh`.
18. `crates/cicada-actors/tests/permits.rs`, near `:1025`: the doc comment says that a `Withdraw` that names its own
    message is refused, and the test does not check it. Add the case.
19. `docs/how-to/upgrading.md`, 0.41.0: what it costs when the nodes of the pools are upgraded last: a run in its cleanup
    ends `failed` at once, and its request or grant stays in the pool until the run is deleted.

Small code:

20. `crates/cicada-sandbox/src/changes.rs:102`: a trust file that cannot be written ends the checkout `badInput`; the
    guide's table gives the runner's own faults `runnerFailed`.
21. `crates/cicada-conformance/tests/interrupt.rs`: `& wait`, as A14 did in `launcher.rs`, so that the shell stays the
    parent on every `sh`.
22. `.gitignore`: the `.tgz` that `npm pack` leaves in `typescript/`.
23. `typescript/test/client.test.ts`, near `:434`: the bound of 2,500 ms on a hanging wait leaves 440 ms on a busy
    machine; 2,900 still catches a missing limit.
24. `docs/guide/typescript.md` and the doc comment of `sendAndWait`: `signal` does not end a send under way, and an abort
    after it throws without the message id. The settings table gives the bounds of `timeoutMs`.
25. `crates/cicada-agents/src/llm.rs:198`: the hint of an unknown key under `llm` lists the moved keys (`doorLimits`,
    `egressNetwork`, `image`) as valid. `:725`: `LlmError` says "the LLM section" for a door without one.
26. Prose of L03 to wrap again: `crates/cicada-agents/src/catalog.rs:251` and `:269`, `run.rs:557`,
    `docs/operations.md:294`, `e2e/tests/suite/agent_run_docker.rs:101` and `:517`.
27. Two warnings of cargo: `cicada-agents` belongs under `dev-dependencies` in `e2e/Cargo.toml:22`, and
    `workspace.package.repository` (`Cargo.toml:26`) is used by no crate.
28. `.claude/agents/builder.md` and `reviewer.md`: all agents of a session share one scratch folder. Each uses a folder
    of its own in it, named after its task, and for a node by hand a free port, checking that its own node has started.
29. `typescript/src/gen.ts:37`: `as` belongs in `RESERVED_TYPES`; a definition of that name does not compile.
30. `typescript/src/schema.ts:158`: a map of a documented union prints its closing `}` on the last variant's line.
31. `docs/guide/typescript.md`, large integers: a float that is a whole number beyond 2^53 can come back as a `bigint`
    too, although its type says `number`.
32. `skills/cicada/SKILL.md:112`: route to the TypeScript guide's `#typed-actors`.
33. `e2e/README.md:136`: a run removes leftovers before it builds the images, not after; `:143`: a run takes about 8
    minutes here, not 3 (AGENTS.md says 3 min 20 s too). Wrap `:136` and `e2e/src/lib.rs:6` again.
34. `docs/guide/actors.md`, end of "When a step fails", and ADR 0113: `Step::take_place` with invalid needs returns a
    permanent error to the flow too. In the paragraph on `cleanup.failure()` "It is the same in every turn" now reads as
    if it meant the handled error.
35. A test: a step's error with a NUL or over 1,000 characters is cleaned and cut in the journal.
36. The changelog entry of A03: on SQLite a `failed` listing still goes by status across all actors.
37. `scripts/test_gate_evidence.py:509`: `time.sleep(0.3)` assumes that the orphan has closed the lock by then. Wait for
    it instead.
38. A test: a panic in one call of `step.all` fails the turn and saves nothing. `docs/guide/actors.md:1429`: after a
    panic the next try makes every call again *that is not saved yet*. ADR 0113 names ADR 0092 under Status too, since
    it changes when `rerun` is set.
39. Two briefs name a check that cargo refuses, `--doc` together with `--test`: they must run apart. Correct it in the
    briefs that are still to do.
40. `typescript/src/http.ts`, `Http.request`: invalid UTF-8 in an answer is replaced; the Rust client refuses it.
41. TypeScript worker: `turn.send(undefined, ...)` from untyped code fails with "Cannot read properties of undefined";
    it must name the address. The header of `typescript/conformance/main.ts` gives the referee's command without `exec`,
    unlike the script and `docs/how-to/test-a-worker.md`. `typescript/test/worker.test.ts`: a blank line is missing
    before `test("an uncertain completion ...")`.
42. Ports in tests, after A22: `sample-service/tests/sample_service.rs:523` picks a free port and hopes to get it; use
    port 0 as the door's tests do. `crates/cicada-client/tests/actor_api.rs:167` wants a closed port: `127.0.0.1:1`, as
    elsewhere in the file. `crates/cicada-app/tests/app.rs:270` and the same check in `a_failing_on_start_...` ask
    whether a port still answers after the node ended, and another test may have it by then. `ChildDoor::all_ready` in
    `crates/cicada-sandbox/tests/door.rs`: a door that dies between "listening on" and ready shows no exit code.
43. TypeScript worker, after T12. `typescript/src/worker/actor.ts`, `reasonOf`: it throws for a thrown
    `Object.create(null)` or an error whose `message` is no text, and that turn is given up without a report; it must
    end `failed`. `worker.ts`: a test for a `concurrency` above 100, where one request still asks for 100 at most. On a
    fatal error, such as a refused token, `run` says nothing until the running turns have ended, up to 45 s later: log it
    at once, as the Rust worker does. The guide: a handler that ignores its signal after a lost lease can still run when
    the same worker starts the actor's next turn.
44. Containers, after A08 (`crates/cicada-containers/src/actor/mod.rs`): when another job takes the name after this job's
    end was recorded, the output retention can still delete the other job's stored outputs; one sentence in "Rules for
    hosts" of `docs/guide/containers.md` says so. `give_up` checks no label, so its report can count the other job's
    files; the doc comment of `output_retention` ("before its outputs were collected") is too broad there.
45. Found by T05. `crates/cicada-axum/src/schema_check.rs:70`: an integer up to 1,024 below -2^63 is accepted and
    rounded to -2^63; refuse it, and take the sentence on it out of `docs/guide/typescript.md`.
    `crates/cicada/src/runtime/system.rs:1205` (`complete_turn`): a leased turn may set a watch for a type that has no
    `Failed` and `Stopped`, which `Turn::watch` refuses in Rust, and the actor fails at its first notice. Refuse it with
    a cause that tells the worker why, unless a stored actor of an older contract would then no longer end its turns.

Add what `backlog/progress.md` names under Found since, when it is of this size.

## Done when

- [ ] Each point is done, or the report says why not.
- [ ] A test for 20, 35, 38 and 43; the others change no behaviour.

## Check

```sh
cargo test -p cicada-examples --test docs --test skill
cargo test -p cicada-sandbox --all-features
cargo test -p cicada-conformance
```

## Out of scope

Anything that needs a design or changes a contract hash.
