# 0108. A TypeScript package in this repository

Date: 2026-12-24

## Status

Accepted (2026-12-24, the owner's decision; built by the tasks T01 to T11 of `backlog/tasks.json`). Amends
[ADR 0008](0008-rust-only.md): this repository now holds a second implementation of the worker and
of the flow engine, in TypeScript, and Rust stays the reference for both.

## Context

A team that writes TypeScript can use a node only through raw HTTP today. Three things make a real TypeScript layer
cheap:

- `docs/openapi.json` describes every route and is checked against the code.
- The fixtures (ADR 0047) and the referee (ADR 0089) already judge a worker in any language.
- A flow is an actor whose state holds a journal: plain JSON, and few messages.

A prototype of the worker exists on the branch `t3/typescript-worker-protocol` (about 980 lines, no dependencies,
built against 0.29.0). The owner wants the full layer: a client, actors, flows and tests in TypeScript, for teams that
write no Rust at all.

## Decision

1. **One package, in `typescript/`.** Its name is `@helico-tech/cicada` and its version is the workspace's version: a
   test fails when they differ. It has four entry points and one command:

   | Entry | What |
   | --- | --- |
   | `@helico-tech/cicada` | The API client: create, send, read state, wait, follow changes, start and await flows |
   | `@helico-tech/cicada/worker` | Hosts actors written in TypeScript on a node, over the lease routes |
   | `@helico-tech/cicada/flow` | Durable flows written in TypeScript, on top of the worker |
   | `@helico-tech/cicada/testing` | One turn or one flow in a test without a node; a helper that starts a dev node |
   | `cicada-ts` | Writes typed actor references from contracts, from files or from a running node |

2. **Rust is the reference; four checks keep TypeScript in step.**

   | Shared form | Check |
   | --- | --- |
   | The HTTP wire types | Generated from `docs/openapi.json`; a test fails on drift |
   | Canonical JSON, contract hashes, lease bodies, status classes | The files in `fixtures/`, read by the tests of both |
   | The behaviour of a worker (W1 to W12) | The referee runs the TypeScript worker in the gate |
   | The flow engine | Cases in `fixtures/flows.json`: state, message and scripted step results in; state and effects out. Both engines run them |

   A change to one of these forms changes both implementations in the same task.

   `fixtures/flows.json` is one file, as the other fixtures are, and each of its cases is one turn: the flow is a small
   program in data, and the whole new state is compared. It leaves out the steps of the pools, panics, and what happens
   before the engine gets the turn. [Cases for a flow engine](../flow-cases.md) has the form.

3. **The same forms on the wire and in the store.** An actor hosted in TypeScript is an ordinary actor to every node.
   A flow in TypeScript has the state and the messages of a Rust flow, so a flow of one language starts and awaits a
   flow of the other, and `cicada.flow-runs` lists both.

4. **No dependencies at run time.** The package uses `fetch` and Web Crypto only. It needs Node 26 or later (and runs on
   Bun 1.5.0 or later, [ADR 0145](0145-bun-is-a-runtime-of-the-typescript-package.md)) and is ESM only. Its sources use
   the part of TypeScript that Node runs as it is, so the tests need no build. The
   development dependencies are `typescript`, `@types/node` and `openapi-typescript`, pinned to exact versions with a
   lockfile. The gate runs `npm ci`, which needs the network, as the advisories check does.

5. **Schemas come from a small builder in the package.** TypeScript has no types at run time, and a contract needs
   the JSON Schema of the state and of each message. The builder gives the schema and the TypeScript type from one
   definition. A plain JSON Schema with a parse function is accepted too, so that a port can register a contract text
   as it is.

6. **Integers that a `number` cannot hold are `bigint`.** They are read and written without loss.

7. **TypeScript talks to a node, never to the store or to Docker.** A container is run by the container job on a Rust
   node; a flow in TypeScript asks it by message. A stock server, `cicada-server`, hosts the ready-made actors and
   that job, as a binary and as an image, for teams that write no Rust.

8. **Distribution.** The packed tarball is attached to each release, next to the skill and fixture archives.
   Publishing to a registry is the owner's step.

## Not in the first version

- Browsers. A node has no CORS handling and only two token scopes, `operator` and `worker`.
- Deno as a supported runtime, and CommonJS. Bun came with [ADR 0145](0145-bun-is-a-runtime-of-the-typescript-package.md).
- A client generated whole from the OpenAPI document: payloads would stay `unknown`, without a retry that keeps the
  message id and without the change stream.

## Consequences

- A change to a wire form, a worker rule or the flow journal costs more: two implementations and their shared cases.
- The gate gets slower and needs `npm ci`. A release has a third asset.
- The lease routes, the fixtures, the referee and the committed `docs/openapi.json` stay; a review of 2026-12-24 had
  proposed to cut them while no second implementation existed.
- Each step of a TypeScript flow is a lease and a completion over HTTP, and both carry the whole state. The cap on a
  request body and on a journal matter more than in a Rust node.
