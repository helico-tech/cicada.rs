# M04 — A token that only reads, and names on tokens

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: node.md: For who merges the fragments, Scopes and names, One line per operator write.

## Problem

Who may look at a dashboard may also delete, as only `operator` reaches the listings. Nothing tells two tokens apart,
so nobody can see who paused or purged something. On the stock server a token cannot be replaced without a break, as
there is one per scope.

## Change

- The scope `read` reaches every `GET` that the merged document describes, and `HEAD` needs what `GET` needs. `GET
  /openapi.json` opens to `read` and to `worker`. For the routes that exist, the `security` of each operation in the
  design's `openapi.json` is the target, with a 403 answer where a known token can be refused.
- A route without a description, such as one of a host's plain `Router`, keeps needing `operator`, also a `GET`.
- A token may have several scopes, with commas. `read` and `worker` do not include each other; `operator` includes
  both.
- A line of the tokens is `<scopes> sha256:<hex> [name]`. The lines of today stay valid.
- One log line for each request that is no `GET` or `HEAD` and needs `operator`: name, method, path and status, never
  the body.
- The stock server: `CICADA_READ_TOKEN`, and in all three variables one or more entries `token` or `name:token` with
  commas.
- An ADR. The guide says that `read` opens every state and message, secrets in them too.

## Done when

- [ ] A test: a `read` and a `worker` token get 403 on a `GET` of a plain `Router` given to `App::routes`.
- [ ] A table test over every route of the merged document: what each scope reaches. A route that is added later is in
      it by itself.
- [ ] Tests: a `read` token gets 403 on a write; `read,worker` sends a message and reads its outcome; the log line has
      the name and not the body.
- [ ] Tests of the stock server's variables, a rotation with two entries among them, and an error for a token that
      cannot be read because of a comma or a colon where it can be told.
- [ ] `docs/how-to/upgrading.md` says that a token with a comma or a colon must be replaced.
- [ ] `docs/guide/app.md` and `docs/guide/server.md` say it, with an example.

## Check

```sh
cargo test -p cicada-axum -p cicada-client --all-features
cargo test -p cicada-app --all-features
cargo test -p cicada-actors --all-features
cargo test -p cicada-server
CICADA_UPDATE_CLI=true cargo test -p cicada-server
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Accounts, expiry, tokens per type, a stored audit table.
