# A40 — Small leftovers: the app and HTTP

Source: the notes of the reviewers, 2026-12-24 and 2026-12-25, split from A28 so that its two halves can be built at
once; the numbers are those of A28. Each is a sentence, a comment or a few lines. Line numbers are those of the day a
point was written: search for the text.

## Change

5. `docs/guide/app.md:356` and the help of `--max-body`: the limit covers the API's routes, not one a host adds with
   `App::http`. Regenerate `docs/reference/cli.md`.
13. `crates/cicada-app/src/node.rs`, `routes`: 202 columns and garbled.
21. `crates/cicada-conformance/tests/interrupt.rs`: `& wait`, as A14 did in `launcher.rs`, so that the shell stays the
    parent on every `sh`.
42. Ports in tests, after A22: `sample-service/tests/sample_service.rs:523` picks a free port and hopes to get it; use
    port 0 as the door's tests do. `crates/cicada-client/tests/actor_api.rs:167` wants a closed port: `127.0.0.1:1`, as
    elsewhere in the file. `crates/cicada-app/tests/app.rs:270` and the same check in `a_failing_on_start_...` ask
    whether a port still answers after the node ended, and another test may have it by then.
45. Found by T05. `crates/cicada-axum/src/schema_check.rs:70`: an integer up to 1,024 below -2^63 is accepted and
    rounded to -2^63; refuse it, with a test, and take the sentence on it out of `docs/guide/typescript.md`.
47. Found by A25. `crates/cicada-client/src/lib.rs:866`: invalid UTF-8 in a successful answer is replaced without a word,
    as reqwest's `text()` does; the TypeScript client now refuses it. Refuse it here too.
48. After A29. `skills/cicada/SKILL.md:87` still says that `--no-auth` is "for a trusted machine only"; the rule is now
    a trusted network, as in `docs/operations.md` and `docs/guide/app.md`. `docs/guide/http.md:158` and `:460`: prose
    over 120 columns. `.github/workflows/ci.yml` installs no Node 26, which `client-tests` and `typescript` need.
53. After F01. A test for the documented 403 of `FlowHandle::status` with a `worker` token (`crates/cicada-client`),
    unless F02 changed that by then.
54. After A30. These tests open PostgreSQL stores without `retrying`, which repeats a connect that got no answer:
    `crates/cicada-app/tests/app.rs:762`, `crates/cicada-client/tests/remote_worker.rs:549`. Leave it when it needs
    more than a few lines.
60. After D02. With `API_TOKEN` set, the sample's own login still runs under `dev`, as it does not look at `ctx.dev`
    (`sample-service/src/app.rs:84`). The sample shows how a host does it, so let it.
61. After D02. `sample-service/src/main.rs:1` and `src/app.rs:49` list only `serve` and `worker` as the commands of a
    node. `CHANGELOG.md`: a blank line splits the list under Added before the entry on `myapp dev`.
65. After D04. The summary of `PUT /types/{name}` in `docs/openapi.json` and the table in `crates/cicada-axum/src/lib.rs`,
    near `:36`, say that the first registration wins and a different one is a 409: a raised version (ADR 0100) and a
    `dev` node (ADR 0114) replace it. The 0.41.0 section of `docs/how-to/upgrading.md` lacks the breaking
    `TurnSource::list_types`.
67. After K02. `docs/guide/http.md`, "Wait over HTTP", the point on the send: after a send that timed out the request may
    still be on its way, so `wait_outcome` can answer `None` at once and the message can arrive later. One sentence: `None`
    does not prove that the send was lost.
70. After K06. `docs/guide/http.md:317`: a line over 120 columns.
75. Found by A21. The lists of actors, messages, turns and the mailbox in the terminal UI stop at 1,000 rows without
    saying so (`crates/cicada-app/src/tui/fetch.rs`, `screen`). Say so on the screen.
76. Found by D03. `send --wait -o json` that times out after a failed attempt gives `"error": null`; the error of that
    attempt is only in the `error:` line. Put it in the JSON too.
77. Found by A12, from reading. On a node with tokens whose host merges `refuse_web_pages(dashboard())`, a path
    without a route may answer 403 with the hint on `--allowed-hosts` when it is called by a public name; axum merges
    the two default fallbacks. Try it; give it a 404 if it is so.
78. Found by A40. `sample-service/tests/sample_service.rs`, `on_shutdown_the_node_stops_and_the_port_is_closed`: the
    port race of point 42.
79. Found by A40. `crates/cicada-client/tests/client.rs`, `send_and_wait_on_a_closed_port_…`, binds a port, frees it and
    expects it closed: use `127.0.0.1:1`, as in `actor_api.rs`.
80. Found by A40. `crates/cicada-client/src/changes.rs:398`: the change stream replaces invalid UTF-8 without a word.
    Refuse it as in 47, with a test, and say in the docs of the stream what the caller sees.

Leave the files of `cicada` and `cicada-macros` alone: A39 has them at the same time.

## Done when

- [x] Each point is done, or the report says why not.
- [x] A test for each point that changes behaviour: 45, 47, 75, 76, 77 and 80.

## Check

```sh
cargo test -p cicada-app -p cicada-axum -p cicada-client -p cicada-conformance -p cicada-sample-service
cargo test -p cicada-app --features tui
cargo test -p cicada-examples --test docs
```

## Out of scope

Anything that needs a design, changes a contract hash or changes what a guarantee promises: name it under Found.
