# N01 — A worker token for some types

Source: the owner, 2026-12-27; [ADR 0087](../../docs/adr/0087-scoped-bearer-tokens-for-serve.md) left it for "a later
change". The first user is one machine with a node, a runner of agent runs and an app in TypeScript, each a process of
its own.

## Problem

A token with the scope `worker` reaches every type. An app that only starts runs which another worker hosts has the same
rights as that worker.

## Change

A `worker` line of the tokens file, and a token in `CICADA_WORKER_TOKEN` of the stock server, takes two optional words:

```text
worker sha256:…  runner
worker sha256:…  shop    hosts=shop.*  calls=cicada.agent-run
```

- `hosts=` takes a type, or `shop.*` for the types below `shop.`: register, lease, renew, release and complete, be the
  watcher, and the effects pause, resume, purge and delete. Hosting a type includes calling it.
- `calls=` takes exact types: create, send, be watched, and the routes of one flow run or one container job.
- A word may be repeated. One word limits the token. A line without them is as today. With `read` or `operator` next to
  `worker`, or an unknown word, the start fails and quotes no token.
- A route that has no rule is closed to a limited token, also one that is added later or that a host adds.
- The effects in the report of a turn follow the same rule: sends, creates and watches need `calls`, controls need
  `hosts`.
- A flow that a token only calls starts from its input: a create of it holds a fresh state and nothing else.
- Saved step results (`include=results`) need `hosts`. The container routes serve a limited token the types that it calls
  and that others host.
- A watch names one actor of a type that the token calls, or a prefix inside its own `hosts=….*`.
- A request that is not allowed is `403` with the problem `forbidden`; its detail names the token, the type and the words
  of its line. An effect that is not allowed is the result `rejected`, not retryable, with the same text, and nothing of
  the report is applied.

The clients and the wire do not change.

## Done when

- [x] `crates/cicada/tests/scopes.rs` tries a limited token on every described route with a hosted, a called and another
      type, and fails for a route without a rule.
- [x] One test per effect: `rejected`, nothing applied, and the message ends `failed` with the reason.
- [x] A TypeScript worker with `hosts=shop.* calls=…` runs a flow that starts, waits for and cancels a run of a type
      that a second worker hosts.
- [x] Tests for the parsing in the file and in the variable, for a path with an encoded type, and for an API under a
      prefix.
- [x] The guides (`app.md`, `server.md` with the three processes, `http.md`, `agents.md`), `docs/reference/server.md`,
      `docs/architecture.md` and an ADR that amends 0087 and 0126. The guide says that a called type acts with the rights
      of its host, that a limit is per type and not per key, and that a token in a variable can no longer hold a space.

## Check

```sh
cargo test -p cicada --all-features --test scopes
cargo test -p cicada-axum
cargo test -p cicada-app
cargo test -p cicada-server
bash scripts/ci/typescript.sh
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

A limit by key, a limit for `read` tokens, users and logins.
