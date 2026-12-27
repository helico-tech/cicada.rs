# N04 — The routes of an agent run

The design is in [the brief of N03](N03-agent-runs-in-the-stock-server.md#design).

## Problem

An app that is no part of the node reads the transcript of a run only through a router that a Rust host mounts, by
the key of a container. It has no route for the files of a run, and no stop that ends with a `RunEnd`.

## Change

Below `/agent-runs/cicada.agent-run/{key}`, always in `serve`, without a catalog there:

- `GET …/transcript`: Server-Sent Events with the wire of today, also while the run goes on. In the split it comes from
  the stored log, at most a few seconds late and without `delta`s.
- `GET …/files` and `GET …/files/content?path=`.
- `POST …/stop`: sends `Stop` to the container of the run, whose end is then a `RunEnd` with the outcome `stopped`.
  Before the container is asked for: `409` `agent-run-not-started`. A stop of an ended run changes nothing.
- They take `read`, or a `worker` token that may call the type (ADR 0146); the stop takes `worker` or `operator`.
- **BREAKING** `AgentRuns::transcript_router` becomes `AgentRuns::routes`, under the tokens of the node.

## Done when

- [ ] A test measures the delay of the transcript with a runner over HTTP: under 5 seconds. It connects again with
      `Last-Event-ID` and misses no event and gets none twice, also when the stored log takes over from the container's.
- [ ] A stop works while the image of the agent or of the door is pulled, while the agent works, and after the end.
- [ ] A limited token reads and stops the runs of the types in its `calls=`, and gets `403` for others; the tests of
      scopes and limits in `crates/cicada/tests` cover the four routes.
- [ ] A path that leaves the folder of the run is refused.
- [ ] ADR 0149, `docs/openapi.json` with `npm run gen`, `docs/guide/agents.md`, `docs/guide/http.md` and the upgrade
      guide.

## Check

```sh
cargo test -p cicada-agents
cargo test -p cicada --all-features
cargo test -p cicada-server
bash scripts/ci/typescript.sh
```

## Out of scope

The TypeScript calls (N05); a stream from the runner through the node; the routes of containers.
