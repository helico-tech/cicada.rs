# N03 — Agent runs in the stock server

Source: Factory, 2026-12-27, and the proof on the local branch `proof/agent-runs` (`e24a4f27`), which passed.

## Problem

The stock server leaves agent runs out, as they need a catalog. So a team that writes no Rust writes the private files of
the sandbox and drives Docker itself. Its app then holds the Docker socket and the key of the LLM.

## Change

- `cicada-server` hosts `cicada.agent-run`, `cicada.agent-container` and `cicada.agent-run.door` when a variable names a
  catalog file, in `serve`, in `dev` and in `worker --server`. Without it the server is as today.
- On one machine a runner with `--server` and the node share a folder for outputs. One process removes old ones.
- The transcript of a run over HTTP by the key of the run, also while it goes on, in the split too: at most a few
  seconds late. A token that may call `cicada.agent-run` reads it (N01).
- The output files of a run over HTTP, by the key of the run.
- A stop of a run that ends with a `RunEnd` and the door's counts, and a sign in `RunEnd` when these counts may be
  incomplete.
- Only the models that the run named pass its door.
- An option of the catalog that keeps no thoughts: not in the log, the transcript or the copy of the session.
- The TypeScript package gets the types of a run and calls for its start, stop, end, transcript and files.

The design decides the order, and may split this into tasks.

## Done when

- [ ] E2E in Docker: a node without the Docker socket, a runner with it, and a TypeScript program with a limited token
      that starts a `command` run, follows its transcript while it runs, stops another, and reads both ends and a file.
- [x] E2E: a kill of the runner and of the node in the middle gives one container and one end.
- [x] The three contracts are pinned in `docs/reference/contracts/`.
- [ ] An ADR; `docs/guide/server.md`, `docs/guide/agents.md` and `docs/guide/typescript.md`; the rule of
      `scripts/ci/dependency-trees.sh`.

## Check

```sh
cargo test -p cicada-server
cargo test -p cicada-agents
bash scripts/ci/dependency-trees.sh
bash scripts/ci/typescript.sh
CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

Mounts, networks and secrets on `cicada.container`; tools of the app written in TypeScript; more than one runner.

## Design

Four tasks. After the first one an app starts a run and reads its end; the others add the rest of this page.

### What a user writes

`agents.toml`, the catalog of [the agents guide](../../docs/guide/agents.md). This is all that a `command` run needs. A
run with an egress profile needs `[door]` too, and Claude Code needs `[door]` and `[llm]`:

```toml
[images.scanner]
reference = "scanner:1"
pull = "never"
[limits]
default = { time = "PT5M", cpuMillis = 1000, memoryBytes = 1073741824, outputBytes = 104857600 }
max = { time = "PT1H", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 1073741824 }
```

The node and the runner, on one machine. The catalog and the secrets are with the runner alone:

```sh
export CICADA_OUTPUTS=/srv/cicada/outputs                                          # the same folder for both
CICADA_WORKER_TOKEN="runner:$RUNNER, app:$APP calls=cicada.agent-run" \
  cicada-server serve --store cicada.db --types none                               # no Docker, no key of the LLM
CICADA_TOKEN=$RUNNER CICADA_AGENTS=agents.toml CICADA_AGENTS_SECRETS=/srv/cicada/secrets \
  cicada-server worker --server http://127.0.0.1:8080                              # has Docker
```

For one developer: `CICADA_AGENTS=agents.toml cicada-server dev`. The app, with `CICADA_TOKEN=$APP`:

```ts
const run = cicada.agentRun("scan-42"); // a FlowRun with four more calls: stop, transcript, files, download
const spec = { image: "scanner", prompt: "", harness: { kind: "command", argv: ["scan", "/in"] } } as const;
await run.start({ author: { id: "app" }, spec });
for await (const event of run.transcript()) console.log(event.seq, event.kind); // connects again by itself
const end = await run.result({ timeoutMs: 600_000 }); // { status: "done", output: RunEnd }
const report = await run.download("report.json");      // a path under /out, one of run.files()
await cicada.agentRun("scan-43").stop();                // its result is a RunEnd with the outcome "stopped"
```

### The tasks

| Task | It holds | Touches | After | Done when |
| --- | --- | --- | --- | --- |
| N03 | The server hosts runs from a catalog; the shared folder; the three contracts; the dependency rule; ADR 0148; `server.md`, `agents.md` | `cicada-server`, `cicada-agents`, ts (generated), e2e, scripts | N02 | 2, 3, and 4 but for `typescript.md` |
| N04 | The routes of a run: transcript, files, stop; the rules for limited tokens; ADR 0149 | `cicada-agents`, `cicada-containers`, `cicada-axum`, `cicada`, ts (generated) | N03 | none alone; tests of its own |
| N05 | `cicada.agentRun` and `typescript.md` | ts, e2e | N04 | 1, and the rest of 4 |
| N06 | Counts that may be incomplete, the chosen models, no thoughts; ADR 0150 | `cicada-sandbox`, `cicada-agents`, ts (generated) | N03; not beside N04 | new lines in its own brief |

Until N05, an app uses `cicada.flow(AgentRunFlow, key)`, which N03 generates, and reads files in the folder.
A start is a `NotFoundError` until the runner has connected once, as it registers the types. The app writes the `author`
itself, so the catalog allows only what every app with such a token may ask for.

### The choices

- **Two variables.** `CICADA_AGENTS` is the catalog and `CICADA_AGENTS_SECRETS` a folder with a file per secret. A bad
  catalog stops the start and names the entry. Containers are named `<CICADA_CONTAINER_PREFIX>agent-…`.
  *Not:* the catalog in the store or over HTTP, as who writes it decides what a run may reach.
- **A folder that the user names is used by `worker --server` too.** The runner writes it, `serve` and `dev` alone
  remove old files. The image's own folder stays unused there, as today. With a catalog and no outputs the start fails.
  *Not:* a copy over HTTP; a check that both see one folder (the guide says it, and S3 stays for two machines).
- **Routes by the key of the run**, below `/agent-runs/cicada.agent-run/{key}`: `GET …/transcript` (Server-Sent Events,
  the wire of today), `GET …/files`, `GET …/files/content?path=`, `POST …/stop`. They are always in `serve`, need no
  catalog there, and take `read` or a `worker` token that may call the type (stop: `worker` or `operator`).
  *Not:* the routes of containers, whose files stay closed to a worker token.
- **The transcript in the split comes from the stored log.** The runner stores it every 2 s and the node reads it every
  2 s, so an event is some 4 s late, and whole: no `delta`s. A node that does not host the container type never asks
  Docker. *Not:* a stream from the runner through the node, which needs a new connection between the two.
- **Stop is a route that sends `Stop` to the container of the run.** The run then ends on its usual path: the door ends,
  its counts are read, `RunEnd` is `stopped`. It works too while an image is pulled, also that of the door, which comes
  before the agent's container. When no runner takes the run there is nothing to stop: after 30 s `run.stop()` fails
  with an error that names `cancel`. A stop of an ended run changes nothing. `cancel` stays as it is: `cancelled`,
  without a `RunEnd`. *Not:* a signal that the flow waits for beside the container, as that adds a field to the state of
  every flow, in Rust and in TypeScript.
- **`RunEnd.countsIncomplete: true`** when the run had a door whose counts are missing, unreadable or not its last. The
  door writes `complete: true` in the last `usage.json` only, so an older door image gives the sign too.
  *Not:* an estimate of what is missing.
- **The door lets through the model of the run and those in `harness.models`.** The runner points the other model names
  of Claude Code at the run's model; N06 checks that on the pinned version. *Not:* a warning only.
- **`[llm] keepThoughts = false`.** The runner drops thoughts before it numbers the events, and takes them out of the
  copy of the session. Files that the agent writes itself stay as they are. An older agent image refuses such a run.
  *Not:* a filter on the node, as the log of the container would still have them.

### On the wire, and what breaks

- New: three contracts, four routes in `docs/openapi.json`, `countsIncomplete`, `harness.models`, `keepThoughts` in
  `run.json`, `complete` in `usage.json`. `AGENTS_VERSION` goes to 8 in N06, once.
- **BREAKING** (N03): a worker over HTTP uses the folder in `CICADA_OUTPUTS`, which it ignored with a warning.
- **BREAKING** (N04): `AgentRuns::transcript_router` becomes `AgentRuns::routes`, under the tokens of the node.
- **BREAKING** (N06): a run whose subagents use another model names it in `harness.models`; build the agent and door
  images again.
