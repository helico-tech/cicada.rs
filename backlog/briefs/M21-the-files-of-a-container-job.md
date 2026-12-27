# M21 — The stored files of a container job over HTTP

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: containers.md: the two routes of files, After the job is gone.

## Problem

What a container left in the output store, such as its results or an agent's patch, can be read only in Rust.

## Change

- `GET …/files` and `…/files/content`: streamed, always as an attachment, with the encoding of the name and the
  content types of the note. Both need `read`; a `worker` token does not reach them.
- A store gets `open_file`, a size and a stream, with a default that reads the whole file.
- The bodies are in `cicada-core/src/api/containers.rs`, as those of flows are in `api/flows.rs`, and the calls in
  `cicada-client`. `cicada-app`, `cicada-client` and `cicada-axum` may not depend on `cicada-containers`, not even for
  tests (`scripts/ci/dependency-trees.sh`): test the commands and the client against the real routes in the tests of
  `cicada-containers` or `cicada-server`.
- `cicada get files`, `cicada download`, and `cicada.containers.files` and `.download`.

Operations, as `openapi.json` of the design has them (`operationId`): `listContainerFiles`, `downloadContainerFile`.

## Done when

- [x] Tests of the names: a quote, a `;`, a name that is not ASCII, `..`, HTML and SVG.
- [x] A test: a file of 64 MiB is served without holding it in memory, from a folder and from an object store.
- [x] A test: the files of a job whose actor is gone are still served.
- [x] A test: a `worker` token gets 403.
- [x] The served document, `docs/openapi.json` and the TypeScript wire types hold the change, and their drift tests
      pass.
- [x] `docs/guide/containers.md` and `docs/guide/typescript.md` say it, with an example.

## Check

```sh
cargo test -p cicada-containers --all-features
cargo test -p cicada-client --all-features
cargo test -p cicada-server
cargo test -p cicada-app --all-features
CICADA_UPDATE_CLI=true cargo test -p cicada-app --features tui
CICADA_UPDATE_CLI=true cargo test -p cicada-server
bash scripts/ci/dependency-trees.sh
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Files of a running container, a zip of all files.
