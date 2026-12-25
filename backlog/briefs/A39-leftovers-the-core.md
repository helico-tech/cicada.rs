# A39 — Small leftovers: the core

Source: the notes of the reviewers, 2026-12-24 and 2026-12-25, split from A28 so that its two halves can be built at
once; the numbers are those of A28. Each is a sentence, a comment or a few lines. Line numbers are those of the day a
point was written: search for the text.

## Change

15. `crates/cicada/src/store/postgres/store.rs`, `TREE_PART`: it bounds the actors of a part, not their messages.
17. Lines over 120 columns that rustfmt leaves: `crates/cicada/src/tests/postgres/store.rs:490`.
45. Found by T05. `crates/cicada/src/runtime/system.rs`, `complete_turn`: a leased turn may set a watch for a type
    that has no `Failed` and `Stopped`, which `Turn::watch` refuses in Rust, and the actor fails at its first notice.
    Refuse it with a cause that tells the worker why, unless a stored actor of an older contract would then no longer
    end its turns. With a test.
49. After A23. `crates/cicada/src/tests/conformance/env.rs`: `Env::reopen` clears `peers`, so the check that a racing case
    does not depend on the clock would miss one that races and then reopens. Keep a flag `raced` of its own.
50. Found by F08. `crates/cicada/src/store/model.rs:663` and `:666`: rustdoc links to `crate::Contract`, which does not
    exist, so `cargo doc` with `-D warnings` fails. Look for other broken links in the workspace with
    `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`, and say whether the gate should run that.
51. After F08. `crates/cicada/src/projection/mod.rs`: a name in `external_sources` that is not in `sources` has no effect,
    but the node logs that its rows come once a worker registers it. Refuse it with the other faults of a projection. A
    test: a node without types logs nothing about sources that are not registered.
53. After F01. `fixtures/status.json` has no success row for `read_state` under `actorApi`.
54. After A30. `retrying` (`crates/cicada/src/tests/postgres/connect.rs`) is not used where a test expects a refusal
    of the store: `src/tests/postgres/store.rs:62`, `src/store/postgres/upgrade_tests.rs:311`, `tests/store.rs:122`;
    it gives such a refusal back at once, so they can use it. The doc of `never_answered` says "before PostgreSQL
    answered", but around a store it also repeats a fault in the middle of a migration.
55. Found by C01 and F04. `CICADA_UPDATE_CONTRACTS=true` leaves a contract snapshot alone whose hash is equal, so a changed
    description stays old in the file until somebody deletes it, and both builders did. Write the file whenever its text
    differs, and let the check name a text that differs, if that is not a nuisance for hosts: the builder judges.
56. Found by D01. `crates/cicada/src/runtime/executor.rs:209`: a message at the claim limit gives two warnings, this one and
    the turn log's. One is enough.
61. After D02. `docs/guarantees.md`, S8: name `type_versions_registering_over_replaces_any_other_contract`, which
    checks that a replaced hash claims nothing. The text of the warning for a lower version (`log_replace_over`,
    `crates/cicada/src/runtime/system.rs`) has no test.
62. After A24. `crates/cicada/src/store/postgres/upgrade_tests.rs`, the test of the plan: a comment on why it sets
    `enable_sort = off` (it rules out a bitmap scan with a sort, which uses the new index as well). `CHANGELOG.md`: the
    entry on migration 17 says only "additive"; its neighbours also say that a 0.40.2 node cannot open the database after.
64. After A35. On SQLite a later page of the outcomes, oldest first, walks the index from `since`: `outcome_page_sql` in
    `crates/cicada/src/store/sqlite/store.rs` gives the index no lower bound at the cursor. A page in the middle of
    400,000 rows took about 1.4 million steps, against 100 newest first. Add `finished_at >=` the cursor's time, with a
    plan test of a later page on both stores. `docs/adr/0117-outcomes-of-one-actor.md`, the third decision, then holds.
    `crates/cicada/src/store/postgres/upgrade_tests.rs`, near `:252`: a line of 140 characters.
66. After K01. `crates/cicada/src/tests/postgres/runtime.rs`, near `:187`
    (`two_nodes_play_ping_pong_run_timers_and_recover_stopped_and_crashed_nodes_turns`) runs on real time and fails on a
    machine short of CPU, 10 of 36 runs with the CPU starved: `timed out after 20s waiting for: 40 hits and 5 ticks`, and
    `left: 3, right: 2` on `attempt` near `:233` and `:250`. A gate runs beside three builders. Give it more room, or
    let it accept one more attempt where the guarantee allows that, without a weaker check of the guarantee.
68. After K04. A message enum written by hand with `Add(i64)` or `Add(Vec<..>)` gets a schema and fails at the first
    send ("cannot serialize tagged newtype variant"). `message_schemas` in `crates/cicada/src/schema.rs`, near `:34`,
    could refuse it at the start of a node, with the text of the macro: such a variant leaves `format` or `items` in its
    schema. `String` looks like an empty variant there; leave it when it needs more than a few lines.
69. After K04. `crates/cicada-macros/src/expand.rs`, `no_key`: a second field of a reference with
    `#[serde(skip_serializing, skip_deserializing)]` is valid by hand, and the macro refuses it, as it knows `skip` alone.
    The refusals of `untagged`, of `state` with arguments and of an `actor_ref` without `message` have no compile-fail
    case. (`cicada-macros` belongs to this task's area.)
70. After K06. `serde_duration` in `crates/cicada/src/time.rs`: `1000.0` is refused, while JSON Schema counts it as an
    `integer`, so a client that writes whole floats fits the schema and gets a `400`. Take a float without a fraction.
    The changelog says that a type that uses `serde_duration` no longer decodes from a format that does not describe
    itself (bincode, postcard). Lines over 120 columns: ADR 0012 line 42, `time.rs:5`.
71. After L01. `docs/architecture.md:252` says of `turn.create_raw` that a node hosting the type refuses an address or a
    state that the type cannot read; a node whose contract was replaced no longer does. No test holds "the hashes are
    compared, not the versions": add one with `replace_contracts()` and a contract at the same version. Lines over 120
    columns: `runtime/system.rs:1435` and `:1716`, `runtime/results.rs:26`.
72. After L01. `SpanLog::install` in `crates/cicada/src/tests/runtime/common.rs`, near `:460`, may miss a log line that a
    parallel test reaches first (tracing's shortcut for a single dispatcher). L01's log test holds a second dispatcher
    for that. Not seen to fail; do the same in `install` if it is a line or two.
73. After L02. `crates/cicada/src/tests/postgres/robustness.rs`, the comment on `dml_role`: the password is `dml`, not
    the name. The comment on `Life::id` in `crates/cicada/src/store/projection.rs` says "from 1"; on PostgreSQL the
    numbers go on from `epoch_seq`. A test that panics between its `CREATE ROLE` and `DROP ROLE` leaves the role in
    the shared database: drop it on every path. A role `dml_r_41507_262_72a8aa` is there from an unknown run; leave
    it.
74. Found by A15. `s6_pending_lists_the_mailbox_in_delivery_order_across_pages` on PostgreSQL needs its sends to land
    within 400 ms and failed once beside a build. Take the time out of it, or give it room.
78. Found by A40's builder. `crates/cicada/src/runtime/system.rs`, the doc of `register_contract`: "the first
    registration wins" is not true for a raised version (ADR 0100) and on a `dev` node (ADR 0114). The same words are near
    `RegisterContractResult::Registered` in `crates/cicada/src/runtime/results.rs` and at the top of
    `crates/cicada/tests/registration.rs`: see whether they are still true there.
79. From the review of A40, with `cicada-axum` and `sample-service` free for these lines only.
    `crates/cicada-axum/src/schema_check.rs`, near `:86`: with `{"type":"number","minimum":-9223372036854775808}` the
    value `-9.223372036854775808e18` gets a `422`, although it equals the minimum, so the comment "a schema of floats
    takes both" is untrue. Correct it, and add the exception in one line to ADR 0026, which says that the door is never
    stricter than the schema. `CHANGELOG.md`, Fixed: drop the entries on `send --wait` ("It used to give `null`") and on
    `refuse_web_pages` ("is a `404` again"), as no release had these faults, and look for others of that kind.
    `sample-service/src/app.rs:2` says `App::http`; the code uses `App::http_with`.
80. Found by this task. `crates/cicada/src/tests/conformance/s1_to_s10.rs`, near `:1455`, the by-prefix case of S6: it
    needs its sends within some ticks, as in 74. `crates/cicada/src/tests/runtime/observer.rs`, near `:1012`,
    `TurnLines`: it may miss a line, as in 72. `docs/guide/core.md`, Contract snapshots: update mode also writes changed
    descriptions.

Leave the files of `cicada-app`, `cicada-axum`, `cicada-client`, `cicada-conformance`, `sample-service` and
`docs/guide/` alone: A40 has them at the same time. (A40 has landed: 53, 79 and 80 name what is free.)

## Done when

- [x] Each point is done, or the report says why not.
- [x] A test for each point that changes behaviour: 45, 51, 68, 69 and 70.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features
cargo test -p cicada-macros
cargo test -p cicada-axum -p cicada-client
```

## Out of scope

Anything that needs a design, changes a contract hash or changes what a guarantee promises: name it under Found.
