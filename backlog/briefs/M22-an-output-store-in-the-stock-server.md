# M22 — The stock server keeps logs and files

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: containers.md, What the stock server needs.

## Problem

The stock server has no output store. When a container is removed, all but the last 200 lines of its log are gone, and
a request cannot ask for files. So the routes of M20 and M21 show little there.

## Change

- `CICADA_OUTPUTS`: a folder, `s3://…` or `none`; `/data/outputs` in the image, `none` outside it. An `s3://` address
  is read with the `AWS_*` variables, and checked at the start.
- `CICADA_OUTPUTS_KEEP_DAYS` (30): a task removes what is older, once at the start and then each hour. An archiver
  keeps running logs.
- `worker --server` ignores the folder that the image sets and warns about one that the user set.
- An optional folder `outputs` on the request of `cicada.container`, in Rust and in the container step of TypeScript.
  Its contract version goes up. An ADR that amends 0116.

## Done when

- [x] E2E on the stock image: a TypeScript flow runs a container that writes a file; after the container is gone its
      whole log and the file are read over HTTP.
- [x] A test in `cicada-server`: what is older than the days to keep is removed at the start, and what is newer stays.
      It sets the times of the stored files back.
- [x] Tests of each form of the variable, and of the two warnings.
- [x] `docs/how-to/upgrading.md` says that the image now uses its volume for logs, how much, and how to turn it off.
- [x] `docs/reference/server.md` names the variables, those of `AWS_*` too.
- [x] `docs/guide/server.md` says it, with an example.

## Check

```sh
cargo test -p cicada-containers --all-features
cargo test -p cicada-server
CICADA_UPDATE_CLI=true cargo test -p cicada-server
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --test docs --test skill
CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

File inputs, mounts and secrets of a container of the stock server.
