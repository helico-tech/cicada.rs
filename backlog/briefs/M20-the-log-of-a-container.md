# M20 — The log of a container over HTTP, live and stored

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: containers.md: Which node can serve a live log, Shared parts, the two routes of the log, Decisions 2 to 6.

## Problem

There is no route for the log of a container. While it runs nobody sees its output, and after the end the API has only
the last 200 lines.

## Change

- `GET …/log` and `…/log/stream` with the position of the note. The routes ask the runtime where a container is, and
  each answer says its source: `container`, `store`, `tail` or `none`.
- The runtime gets `logs_tail`, with a default for other runtimes.
- The loop of the agent transcript moves to `cicada-containers`, and the transcript uses it and the same test of where
  a container is. Its route stays as it is for the host. The containers of agents keep their rule for lines that are
  not stored, which the position counts by.
- The bodies are in `cicada-core/src/api/containers.rs`, as those of flows are in `api/flows.rs`, and the calls in
  `cicada-client`. `cicada-app`, `cicada-client` and `cicada-axum` may not depend on `cicada-containers`, not even for
  tests (`scripts/ci/dependency-trees.sh`): test the commands and the client against the real routes in the tests of
  `cicada-containers` or `cicada-server`.
- From the store to the runtime a reader goes on at `LogEnd::read_from()` (landed with M24), not at `end.cursor`:
  a log that was started and has no page yet has a cursor that no runtime made.
- `cicada logs <type>/<key> [-f] [--tail N]`, and `cicada.containers.log` and `.followLog`, which connects again from
  its last position. An ADR if the runtime trait or the transcript changes for a host.

Operations, as `openapi.json` of the design has them (`operationId`): `readContainerLog`, `streamContainerLog`.

## Done when

- [x] Tests with `FakeRuntime`: a log read live, from the store, and across a change from one to the other, without a
      lost or repeated line. The example of the review, five lines stored with the cursor 100:2, is one of them.
- [x] A test: the log of an agent container with `delta` events, read live and then from the store by its position,
      loses and repeats no stored line.
- [x] A test: `tail` of a running container whose stored log reached its cap gives the last lines.
- [x] Tests: a node without a runtime reads the store; a job whose actor is gone still shows its stored log; the 33rd
      reader sees new lines; an open stream does not hold back the stop of a node.
- [x] E2E on the stock image: `cicada logs -f` follows a running container to its end.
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
cargo test -p cicada-agents
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --test docs --test skill
CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

Search in a log, a filter by time. Files: M21.
