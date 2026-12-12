# Design

The image that runs an agent: a Dockerfile with a stage that builds `cicada-sandbox` as a static Linux binary, a
small command image and an example Claude Code image, and one E2E class that runs `agent-run` on real Docker (ADR
0097, part 11; `sandbox-runner` decision 8). No library code changes. Version: the batch's, nothing breaks.

## Decisions

1. **One Dockerfile, three targets**, `images/agent/Dockerfile`, built from the repository root (the root
   `.dockerignore` of `sample-service` serves; it keeps `target/`, `.git/` and `.claude/` out):
   - `sandbox`: a build stage on `rust:1.94-alpine` with `musl-dev` runs `cargo build --release --locked -p
     cicada-sandbox --bin cicada-sandbox`, with the build caches as `sample-service` has them; the target itself is
     `FROM scratch` with only `/usr/local/bin/cicada-sandbox`, so a user's tag of it is a few MB (review note 2). musl
     links statically, so the binary runs in any Linux image of the same machine type; that it runs in the Debian and
     Node images, which have no musl loader, proves it (review note 1). amd64 and arm64 build natively.
   - `command`: `debian:bookworm-slim` with `git` and `ca-certificates`, the binary, a user `agent` (uid 10001) with
     the home folder `/home/agent`, as Claude Code and `git` write under `$HOME` (review note 4), `/work` and `/out`
     owned by it, `USER agent`, `WORKDIR /work`, `ENTRYPOINT ["/usr/local/bin/cicada-sandbox", "run"]`, so the runner
     is process 1 (the container job leaves `init` off). The comment of the root `.dockerignore` names both builds.
   - `claude-code`: the same on `node:24-bookworm-slim`, with `@anthropic-ai/claude-code@2.1.346` installed globally,
     the version the harness is tested on. Raising it is a change of its own, with new recordings.

   Not taken: a published image (`sandbox-runner` review Q2: a user builds from the tag); copying the binary in at
   start (ADR 0097, later).

2. **A user's own image** takes the binary from the `sandbox` target, built from the tag:

   ```sh
   docker build --target sandbox -t cicada-sandbox:0.36.0 -f images/agent/Dockerfile \
     https://github.com/helico-tech/cicada.rs.git#v0.36.0
   ```

   and `COPY --from=cicada-sandbox:0.36.0 /usr/local/bin/cicada-sandbox /usr/local/bin/` in their own Dockerfile,
   with the user, folders and entry point of the `command` target. The Dockerfile's header says so.

3. **E2E: `AgentRunDockerTest`**, a class like `ContainerDockerTest`: in the test process, an `ActorSystem` on a
   SQLite file with `AgentRuns` of a test `Runs`, `DockerRuntime` and a `FolderOutputStore` in a temporary folder, on
   real time. The `command` and `claude-code` targets (`cicada-rs-e2e-agent:command` and `:claude-code`) are built
   where the suite builds its sample image, outside the 240 s step limit (review note 3); the build cache keeps reruns
   short. Steps, each a `command` run through `agent-run`:
   - on the `command` image, a run whose program writes a valid `/out/result.json` holding `id -u`,
     `/proc/1/cmdline` and the owners of `/work` and `/out` answers `completed`, the result shows uid 10001, process 1
     `cicada-sandbox run` and both folders owned by it, and its container is gone (review note 1);
   - a run that writes an invalid result answers `invalidOutput`;
   - a run that sleeps, cancelled, ends cancelled and leaves no container;
   - on the `claude-code` image, the argv `claude --version` answers `completed` (review B2).

   The settings' prefix is `cicada-rs-e2e-agent-`. Agent containers carry no label (`agent-run` gives none), so the
   class's hooks and the suite's teardown remove them by name, `name=^cicada-rs-e2e-agent-`, and the steps check with
   the same filter that none is left (review B1). Run alone with `CICADA_E2E_ONLY=AgentRunDockerTest`.

## Breakage

- Nothing breaks. The E2E suite gains a class and an image build, so it needs Docker Hub and npm.
- Handoff: a section of the crate's guide, "Build an agent image" (the targets, a user's own image, the pinned Claude
  Code), the class's paragraph in `e2e/README.md`, and an `AGENTS.md` map row for `images/`.

## Design review

Round 1 (`agent-image.design.1`, not yet): B1 removal by name; B2 `claude --version` through a run; B3 `Crates:`
names `cicada-agents`. Notes taken: the run's result proves the user, process 1 and the static binary; `sandbox` from
`scratch`; the builds outside the step limit; a home folder; the `.dockerignore` comment and the map row.
