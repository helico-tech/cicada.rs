# Docs handoff for agent-image

Version: 0.36.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`images/agent/Dockerfile` builds the image an agent runs in (ADR 0097, part 11). It has three targets, all built from
the repository root, whose `.dockerignore` now names this build too:

- `sandbox`: `FROM scratch` with only `/usr/local/bin/cicada-sandbox`, a static binary built on musl
  (`rust:1.94-alpine`). It runs in any Linux image of the same machine type, also one without a musl loader, such as
  Debian or Node. A few MB.
- `command`: `debian:bookworm-slim` with `git` and `ca-certificates`, for command runs.
- `claude-code`: `node:24-bookworm-slim` with `git` and `@anthropic-ai/claude-code@2.1.346` installed globally, the
  version the Claude Code harness is tested on (`crates/cicada-sandbox/tests/recordings`).

`command` and `claude-code` both have the user `agent` (uid 10001, home folder `/home/agent`), `/work` and `/out`
owned by it, `USER agent`, `WORKDIR /work`, and `ENTRYPOINT ["/usr/local/bin/cicada-sandbox", "run"]`, so the runner
is process 1 (the agent container has no init process). No image is published: a user builds from the tag. No library
code changes.

Proven by the E2E class `AgentRunDockerTest` (`e2e/tests/suite/agent_run_docker.rs`), one test per scenario of
`specs/agent-image`. No guarantee row changes. No doc block of a guide breaks.

## 1. The agents guide: build an agent image

**Where.** The agents guide that agent-spec's handoff starts (proposed `docs/guide/agents.md`), a section after
`Running a run` (agent-run's handoff), such as `Build an agent image`.
**Text.** A run's image needs `cicada-sandbox run` as its entry point, a user that is not root with a home folder (git
and Claude Code write under `$HOME`), and `/work` and `/out` owned by that user. `images/agent/Dockerfile` has two
ready images and the binary alone:

```sh
docker build --target command -f images/agent/Dockerfile -t agent-command .       # Debian, git
docker build --target claude-code -f images/agent/Dockerfile -t agent-claude .    # Node, git, Claude Code 2.1.346
docker build --target sandbox -f images/agent/Dockerfile -t cicada-sandbox .      # the binary alone, FROM scratch
```

Run them from the repository root. To make your own image, build the `sandbox` target from a release tag, without a
checkout:

```sh
docker build --target sandbox -t cicada-sandbox:0.36.0 -f images/agent/Dockerfile \
  https://github.com/helico-tech/cicada.rs.git#v0.36.0
```

and copy the binary in, with the user, folders and entry point of the `command` target:

```dockerfile
FROM debian:bookworm-slim
COPY --from=cicada-sandbox:0.36.0 /usr/local/bin/cicada-sandbox /usr/local/bin/
# git: the runner checks the run's commit out with it.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates git \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 10001 --user-group --create-home --home-dir /home/agent agent \
 && mkdir -p /work /out && chown agent:agent /work /out
USER agent
WORKDIR /work
ENTRYPOINT ["/usr/local/bin/cicada-sandbox", "run"]
```

Then name the image's tag in the catalog (`images.<name>.reference`), with `pull: never` for an image that only exists
on the Docker host.
**Caveats.** No image is published. The binary is static, so it runs in any Linux image of its machine type; build it
on the machine type of your Docker hosts (amd64 and arm64 build natively). The Claude Code version is pinned on
purpose: raising it is a change of its own, with new recordings. Claude Code runs still need the LLM door
(`sandbox-door-llm`); until then only command runs are useful, and `claude --version` is what the E2E class runs. The
image's user must be able to write `/out` and make `/work`. The ready-made `Catalog` refuses a mount at, in or holding
`/in`, `/out`, `/work` or `/tmp` (`Catalog::new` returns a `CatalogError`), so with it these folders come from the image. In an image whose `/out`
the user cannot write, the runner leaves no `end.json`, and the run ends `failed` with the reason `noEndFile`; a `/work`
the runner cannot make, or a checkout that fails, ends the run `failed` with the reason `badInput`.

## 2. `e2e/README.md`: the agent run class

**Where.** `e2e/README.md`, the list of classes after `ObjectStoreDockerTest`, and the order of classes under `Run the
suite`.
**Text.** `AgentRunDockerTest` runs twelfth: `AgentRun` of `cicada-agents` with `DockerRuntime`, in the test process,
on a node on a SQLite file with a `FolderOutputStore` in a temporary folder, on real time. The suite builds the
`command` and `claude-code` targets of `images/agent/Dockerfile` as `cicada-rs-e2e-agent:command` and
`cicada-rs-e2e-agent:claude-code` right after the sample image, outside the 4-minute bound of a test; so it needs
Docker Hub and npm, and the first build compiles `cicada-sandbox` in Docker. The class's catalog names them `command`
and `claude-code` with `pull: never`. Its tests: a command run whose result reports `id -u`, `/proc/1/cmdline` and the
owners of `/work` and `/out` answers `completed` with uid 10001, process 1 `/usr/local/bin/cicada-sandbox run` and both
folders owned by 10001; a run whose result the schema refuses answers `invalidOutput`; a `sleep 300` run cancelled once
its container runs ends cancelled; and `claude --version` on the `claude-code` image answers `completed`, its
transcript showing `2.1.346 (Claude Code)`. Each checks that no container is left. Agent containers carry no label, so
everything is named `cicada-rs-e2e-agent-*`: the class's hooks and the suite's teardown remove containers by that name.
Run only this class with `CICADA_E2E_ONLY=AgentRunDockerTest` (the stack still comes up first). By hand:

```sh
docker rm -f -v $(docker ps -aq --filter name=^cicada-rs-e2e-agent-)
```

Under `Run the suite`, the build line gains the agent images, and the class order ends with "agent runs".

## 3. `AGENTS.md`: a map row for `images/`

**Where.** `AGENTS.md`, `Map`, a row after `crates/cicada-sandbox` or before `examples/`.
**Text.** `| `images/agent/` | The agent image (ADR 0097): `Dockerfile` with the targets `sandbox` (the static
`cicada-sandbox` alone, `FROM scratch`), `command` and `claude-code` (Claude Code pinned), built from the repository
root; run by the E2E class `AgentRunDockerTest` |`

## Blocking

None.

## Status

Proposed text for the agents guide, `e2e/README.md` and `AGENTS.md`; none of it is written yet. Checks run:
`docker build` of each target and `cicada-sandbox --version` in the `command` and `claude-code` images;
`CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e` (4 passed, no `cicada-rs-e2e-agent-`
container left); `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`;
`cargo test -p cicada-e2e`; `cargo test -p cicada-examples --test docs` and `--test skill`;
`openspec validate agent-image --strict`. All pass.
