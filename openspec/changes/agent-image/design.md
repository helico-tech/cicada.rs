# Design

The image that runs an agent: a Dockerfile with a stage that builds `cicada-sandbox` as a static Linux binary, a
small command image and an example Claude Code image, and one E2E class that runs `agent-run` on real Docker (ADR
0097, part 11; `sandbox-runner` decision 8). No library code changes. Version: the batch's, nothing breaks.

## Decisions

1. **One Dockerfile, three targets**, `images/agent/Dockerfile`, built from the repository root (the root
   `.dockerignore` of `sample-service` serves; it keeps `target/`, `.git/` and `.claude/` out):
   - `sandbox`: `rust:1.94-alpine` with `musl-dev`, `cargo build --release --locked -p cicada-sandbox --bin
     cicada-sandbox` with the build caches as `sample-service` has them, the binary at `/usr/local/bin/cicada-sandbox`.
     musl links statically, so the binary runs in any Linux image of the same machine type; amd64 and arm64 build
     natively. The builder checks `ldd` reports it static.
   - `command`: `debian:bookworm-slim` with `git` and `ca-certificates`, the binary, a user `agent` (uid 10001),
     `/work` and `/out` owned by it, `USER agent`, `WORKDIR /work`, `ENTRYPOINT ["/usr/local/bin/cicada-sandbox",
     "run"]`, so the runner is process 1 (the container job leaves `init` off).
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
   real time. Its `before_all` builds the `command` and `claude-code` targets (`cicada-rs-e2e-agent:command` and
   `:claude-code`); the build cache keeps reruns short. Steps, each a `command` run of the `command` image:
   - a run that writes a valid `/out/result.json` answers `completed` with the result, and its container is gone;
   - a run that writes an invalid one answers `invalidOutput`;
   - a run that sleeps, cancelled, ends cancelled and leaves no container;
   - the `claude-code` image starts the runner (`cicada-sandbox --version` as its command) and holds `claude`.
   Containers carry the suite's `CONTAINER_LABEL` through the settings' prefix `cicada-rs-e2e-agent-` and its hooks
   sweep them. Run alone with `CICADA_E2E_ONLY=AgentRunDockerTest`.

## Breakage

- Nothing breaks. The E2E suite gains a class and an image build, so it needs Docker Hub and npm.
- Handoff: a section of the crate's guide, "Build an agent image" (the targets, a user's own image, the pinned Claude
  Code), and the class's paragraph in `e2e/README.md`.
