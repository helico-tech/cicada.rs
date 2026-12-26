# M14 — What each worker is and what it does now

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: node.md, GET /workers.

## Problem

`GET /workers` gives an id, which is random unless it is set, the types and a status. It does not say which machine or
program a worker is, and one worker cannot be opened.

## Change

- An optional `about` in `POST /leases`: label, host name, runtime with its version, package version, app version and
  concurrency. The Rust and the TypeScript worker fill in what they know; label and app version are options of both.
  The runtime tells Node from Bun.
- A nullable column `workers.about`, written with the row of the worker, at most once per 10 s as now.
- `GET /workers/{worker}` with the running turns.
- `fixtures/` gets a lease body with `about`; those without it stay as they are. `docs/how-to/test-a-worker.md` says
  that it is optional.
- `cicada get workers`, `get worker` and the terminal UI show it; `cicada.workers.get` in TypeScript.

Operations, as `openapi.json` of the design has them (`operationId`): `leaseTurns`, `listWorkers`, `getWorker`.

## Done when

- [ ] A test: a worker without `about` works as before and shows null.
- [ ] A test over HTTP: a Rust and a TypeScript worker show their runtime, label and concurrency, and a running turn
      with its start.
- [ ] The referee passes W1 to W12.
- [ ] `docs/how-to/upgrading.md` says: nodes before workers, as an older node refuses the field.
- [ ] The served document, `docs/openapi.json` and the TypeScript wire types hold the change, and their drift tests
      pass.
- [ ] `docs/guide/typescript.md` and `docs/guide/app.md` say it, with an example.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada-core
cargo test -p cicada-axum -p cicada-client --all-features
cargo test -p cicada-app --all-features
cargo test -p cicada-conformance --test app_worker
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm ci && npm run gen)
bash scripts/ci/typescript.sh
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Logs, CPU and memory of a worker.
