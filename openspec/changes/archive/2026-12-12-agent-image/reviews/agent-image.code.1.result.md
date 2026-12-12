Verdict: fix needed

## Blocking

1. `e2e/tests/suite/agent_run_docker.rs:112-114`, `Node::ended` returns at the first status that is not `Running`. That includes `Cancelling`. A `Cancel` commits `Cancelling` (`flow.rs` `cancel`), and it stays while `on_cancel` sends `Stop`, waits for the container's end (a `docker stop`, a log read and an `/out` copy), sends `Remove` and gives the pools back. That is several turns. The 200 ms poll can land inside that window, and then line 185 (`FlowStatus::Cancelled`) fails. The builder's pass was a fast machine; a slower Docker host in the batch gate will fail it now and then. Fixed: wait for an end state (`!matches!(status, Running | Cancelling)`).

2. `docs-handoff.md:64-66` is untrue: "a mount there that the user cannot write ends the run `badInput`". `RunOutcome` has no `badInput`. `Catalog` refuses a mount at, in or holding `/in`, `/out`, `/work` or `/tmp` (`catalog.rs:22,179`), so the run is `refused`. Outside the catalog, every mount is read-only. If the user cannot write `/out`, the runner cannot write `end.json`, so the run ends `failed` (`noEndFile`). Only a `/work` that cannot be created, or a checkout into it that fails, gives `failed` (`badInput`). Fixed: the caveat says what an image must give its user, and those outcomes.

## Notes

- The handoff's "own image" Dockerfile has no `git` or `ca-certificates`. The runner needs `git` for a checkout.
- A step that panics never calls `node.stop()`, and `ActorSystem` has no `Drop`, so that node keeps driving its run. A small guard would stop it.
- Both Dockerfiles share the cache mounts `/src/target` and the registry (the default `id` is the target path). This works, but an `id=` per Dockerfile keeps the musl and glibc caches apart.

## Not checked

I ran no build, `docker build` or E2E run; finding 1 comes from reading the code. I did not check that `claude-code@2.1.346` and `rust:1.94-alpine` exist, or the amd64 build.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
