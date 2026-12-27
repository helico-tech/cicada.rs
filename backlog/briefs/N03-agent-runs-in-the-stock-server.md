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
- [ ] E2E: a kill of the runner and of the node in the middle gives one container and one end.
- [ ] The three contracts are pinned in `docs/reference/contracts/`.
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
