# N05 — Agent runs from TypeScript

The design is in [the brief of N03](N03-agent-runs-in-the-stock-server.md#design).

## Problem

After N04 an app in TypeScript still calls the routes of a run by hand, and connects again by itself.

## Change

- `cicada.agentRun(key)`: a `FlowRun` of `cicada.agent-run` with four more calls: `stop`, `transcript`, `files` and
  `download`. The types of a run, its end and the events of its transcript.
- `transcript()` connects again by itself and ends with the run. `stop()` repeats a `409` `agent-run-not-started` for 30
  seconds; its error then names `cancel`.
- A section in `docs/guide/typescript.md`, in the package's tests of the guide's blocks.

## Done when

- [x] E2E in Docker: a node without the Docker socket, a runner with it, and a TypeScript program with a limited token
      that starts a `command` run, follows its transcript while it runs, stops another, and reads both ends and a file.
- [x] The tests run on Node and on Bun; `transcript()` survives a restart of the node.
- [x] An event of a kind that the package does not know reaches the program, and does not end the loop.

## Check

```sh
bash scripts/ci/typescript.sh
CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

Tools of the app written in TypeScript; a call in a TypeScript flow beyond the actor step that is there.
