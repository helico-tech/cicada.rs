# M02 — Workers in the command line and the terminal UI

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.

## Problem

`GET /workers` exists since ADR 0084 and `ActorClient::workers` reads it, but neither `cicada get` nor `cicada tui`
shows workers. ADR 0084 promised both as a follow-up. With TypeScript workers this is where one sees whether anything
runs.

## Change

- `cicada get workers`: id, status, types, running turns, first and last seen, in the form of `get nodes`, also as
  JSON.
- `cicada get worker <id>`: the same worker with its running turns, from `GET /turns?node=<id>`.
- A table of workers in the terminal UI, beside that of nodes.

## Done when

- [x] Tests of both commands against a node with a worker over HTTP, one of them idle and one with a running turn.
- [x] A test of the terminal UI's table.
- [x] `docs/reference/cli.md` and `docs/reference/server.md` are regenerated, and `docs/operations.md` names the
      command.

## Check

```sh
cargo test -p cicada-app --all-features
CICADA_UPDATE_CLI=true cargo test -p cicada-app --features tui
CICADA_UPDATE_CLI=true cargo test -p cicada-server
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

What a worker says about itself: M14.
