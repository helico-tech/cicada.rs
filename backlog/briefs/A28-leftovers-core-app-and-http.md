# A28 — Small leftovers: the core, the app and HTTP

Source: the notes of the reviewers, 2026-12-24, split from A19 so that they can be done beside other tasks; the numbers
are those of A19. Each is a sentence, a comment or a few lines. Line numbers are those of the day: search for the text.

## Change

5. `docs/guide/app.md:356` and the help of `--max-body`: the limit covers the API's routes, not one a host adds with
   `App::http`. Regenerate `docs/reference/cli.md`.
13. `crates/cicada-app/src/node.rs`, `routes`: 202 columns and garbled.
15. `crates/cicada/src/store/postgres/store.rs`, `TREE_PART`: it bounds the actors of a part, not their messages.
17. Lines over 120 columns that rustfmt leaves: `crates/cicada/src/tests/postgres/store.rs:490`.
21. `crates/cicada-conformance/tests/interrupt.rs`: `& wait`, as A14 did in `launcher.rs`, so that the shell stays the
    parent on every `sh`.
42. Ports in tests, after A22: `sample-service/tests/sample_service.rs:523` picks a free port and hopes to get it; use
    port 0 as the door's tests do. `crates/cicada-client/tests/actor_api.rs:167` wants a closed port: `127.0.0.1:1`, as
    elsewhere in the file. `crates/cicada-app/tests/app.rs:270` and the same check in `a_failing_on_start_...` ask
    whether a port still answers after the node ended, and another test may have it by then.
45. Found by T05. `crates/cicada-axum/src/schema_check.rs:70`: an integer up to 1,024 below -2^63 is accepted and
    rounded to -2^63; refuse it, and take the sentence on it out of `docs/guide/typescript.md`.
    `crates/cicada/src/runtime/system.rs:1205` (`complete_turn`): a leased turn may set a watch for a type that has no
    `Failed` and `Stopped`, which `Turn::watch` refuses in Rust, and the actor fails at its first notice. Refuse it with
    a cause that tells the worker why, unless a stored actor of an older contract would then no longer end its turns.
47. Found by A25. `crates/cicada-client/src/lib.rs:866`: invalid UTF-8 in a successful answer is replaced without a word,
    as reqwest's `text()` does; the TypeScript client now refuses it. Refuse it here too.
48. After A29. `skills/cicada/SKILL.md:87` still says that `--no-auth` is "for a trusted machine only"; the rule is now
    a trusted network, as in `docs/operations.md` and `docs/guide/app.md`. `docs/guide/http.md:158` and `:460`: prose
    over 120 columns. `.github/workflows/ci.yml` installs no Node 26, which `client-tests` and `typescript` need.
49. After A23. `crates/cicada/src/tests/conformance/env.rs`: `Env::reopen` clears `peers`, so the check that a racing case
    does not depend on the clock would miss one that races and then reopens. Keep a flag `raced` of its own.
50. Found by F08. `crates/cicada/src/store/model.rs:663` and `:666`: rustdoc links to `crate::Contract`, which does not
    exist, so `cargo doc` with `-D warnings` fails. Look for other broken links in the workspace with
    `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`, and say whether the gate should run that.
51. After F08. `crates/cicada/src/projection/mod.rs`: a name in `external_sources` that is not in `sources` has no effect,
    but the node logs that its rows come once a worker registers it. Refuse it with the other faults of a projection. A
    test: a node without types logs nothing about sources that are not registered.
53. After F01. `fixtures/status.json` has no success row for `read_state` under `actorApi`. A test for the documented 403
    of `FlowHandle::status` with a `worker` token, unless F02 changed that by then.
54. After A30. `retrying` (`crates/cicada/src/tests/postgres/connect.rs`) is not used where a test expects a refusal of
    the store: `src/tests/postgres/store.rs:62`, `src/store/postgres/upgrade_tests.rs:311`, `tests/store.rs:122`; it gives
    such a refusal back at once, so they can use it. Other crates open stores without it:
    `crates/cicada-app/tests/app.rs:762`, `crates/cicada-client/tests/remote_worker.rs:549`. The doc of `never_answered`
    says "before PostgreSQL answered", but around a store it also repeats a fault in the middle of a migration.
55. Found by C01 and F04. `CICADA_UPDATE_CONTRACTS=true` leaves a contract snapshot alone whose hash is equal, so a changed
    description stays old in the file until somebody deletes it, and both builders did. Write the file whenever its text
    differs, and let the check name a text that differs, if that is not a nuisance for hosts: the builder judges.
56. Found by D01. `crates/cicada/src/runtime/executor.rs:209`: a message at the claim limit gives two warnings, this one and
    the turn log's. One is enough.
60. After D02. With `API_TOKEN` set, the sample's own login still runs under `dev`, as it does not look at `ctx.dev`
    (`sample-service/src/app.rs:84`). The sample shows how a host does it, so let it.
61. After D02. `docs/guarantees.md`, S8: name `type_versions_registering_over_replaces_any_other_contract`, which checks that
    a replaced hash claims nothing. `sample-service/src/main.rs:1` and `src/app.rs:49` list only `serve` and `worker` as
    the commands of a node. `CHANGELOG.md`: a blank line splits the list under Added before the entry on `myapp dev`. The
    text of the warning for a lower version (`log_replace_over`, `crates/cicada/src/runtime/system.rs`) has no test.
62. After A24. `crates/cicada/src/store/postgres/upgrade_tests.rs`, the test of the plan: a comment on why it sets
    `enable_sort = off` (it rules out a bitmap scan with a sort, which uses the new index as well). `CHANGELOG.md`: the
    entry on migration 17 says only "additive"; its neighbours also say that a 0.40.2 node cannot open the database after.
63. After F06. `cargo doc -p cicada --all-features` with `RUSTDOCFLAGS="-D warnings"` fails on two links in
    `crates/cicada/src/store/model.rs`, near `:663` and `:666`.
64. After A35. On SQLite a later page of the outcomes, oldest first, walks the index from `since`: `outcome_page_sql` in
    `crates/cicada/src/store/sqlite/store.rs` gives the index no lower bound at the cursor. A page in the middle of
    400,000 rows took about 1.4 million steps, against 100 newest first. Add `finished_at >=` the cursor's time, with a
    plan test of a later page on both stores. `docs/adr/0117-outcomes-of-one-actor.md`, the third decision, then holds.
    `crates/cicada/src/store/postgres/upgrade_tests.rs`, near `:252`: a line of 140 characters.
65. After D04. The summary of `PUT /types/{name}` in `docs/openapi.json` and the table in `crates/cicada-axum/src/lib.rs`,
    near `:36`, say that the first registration wins and a different one is a 409: a raised version (ADR 0100) and a
    `dev` node (ADR 0114) replace it. The 0.41.0 section of `docs/how-to/upgrading.md` lacks the breaking
    `TurnSource::list_types`.
66. After K01. `crates/cicada/src/tests/postgres/runtime.rs`, near `:187`
    (`two_nodes_play_ping_pong_run_timers_and_recover_stopped_and_crashed_nodes_turns`) runs on real time and fails on a
    machine short of CPU, 10 of 36 runs with the CPU starved: `timed out after 20s waiting for: 40 hits and 5 ticks`, and
    `left: 3, right: 2` on `attempt` near `:233` and `:250`. A gate runs beside three builders. Give it more room, or
    let it accept one more attempt where the guarantee allows that, without a weaker check of the guarantee.
67. After K02. `docs/guide/http.md`, "Wait over HTTP", the point on the send: after a send that timed out the request may
    still be on its way, so `wait_outcome` can answer `None` at once and the message can arrive later. One sentence: `None`
    does not prove that the send was lost.
68. After K04. A message enum written by hand with `Add(i64)` or `Add(Vec<..>)` gets a schema and fails at the first
    send ("cannot serialize tagged newtype variant"). `message_schemas` in `crates/cicada/src/schema.rs`, near `:34`,
    could refuse it at the start of a node, with the text of the macro: such a variant leaves `format` or `items` in its
    schema. `String` looks like an empty variant there; leave it when it needs more than a few lines.
69. After K04. `crates/cicada-macros/src/expand.rs`, `no_key`: a second field of a reference with
    `#[serde(skip_serializing, skip_deserializing)]` is valid by hand, and the macro refuses it, as it knows `skip` alone.
    The refusals of `untagged`, of `state` with arguments and of an `actor_ref` without `message` have no compile-fail
    case. (`cicada-macros` belongs to this task's area.)
70. After K06. `serde_duration` in `crates/cicada/src/time.rs`: `1000.0` is refused, while JSON Schema counts it as an
    `integer`, so a client that writes whole floats fits the schema and gets a `400`. Take a float without a fraction. The
    changelog says that a type that uses `serde_duration` no longer decodes from a format that does not describe itself
    (bincode, postcard). Lines over 120 columns: `docs/guide/http.md:317`, ADR 0012 line 42, `time.rs:5`.
71. After L01. `docs/architecture.md:252` says of `turn.create_raw` that a node hosting the type refuses an address or a
    state that the type cannot read; a node whose contract was replaced no longer does. No test holds "the hashes are
    compared, not the versions": add one with `replace_contracts()` and a contract at the same version. Lines over 120
    columns: `runtime/system.rs:1435` and `:1716`, `runtime/results.rs:26`.
72. After L01. `SpanLog::install` in `crates/cicada/src/tests/runtime/common.rs`, near `:460`, may miss a log line that a
    parallel test reaches first (tracing's shortcut for a single dispatcher). L01's log test holds a second dispatcher
    for that. Not seen to fail; do the same in `install` if it is a line or two.

Add what `backlog/progress.md` names under Found since for this area, when it is of this size.

## Done when

- [ ] Each point is done, or the report says why not.
- [ ] A test for both parts of 45; the others change no behaviour.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features
cargo test -p cicada-app -p cicada-axum -p cicada-client -p cicada-conformance
```

## Out of scope

Anything that needs a design or changes a contract hash.
