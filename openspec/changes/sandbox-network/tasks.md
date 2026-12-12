# Tasks

Normal lane. Version: 0.37.0, as this change is **BREAKING**: start a `## 0.37.0 — unreleased` section of
`CHANGELOG.md` above 0.36.3, with its summary and a **Breaking** entry. Follow `design.md`; the specs are
`specs/container-runtime`, `specs/container-actor` and `specs/agent-run`.

- [x] 1. **The runtime removes one network.** Decision 1: `ContainerRuntime::remove_network(name) -> NetworkRemoval`
  (`Removed`, `Absent`, `InUse`), required. `DockerRuntime` inspects the network by its exact name and deletes it by
  the id it found; Docker's 403 and 409 for active endpoints are `InUse`, a missing network `Absent`. Docker's answer
  to an `ensure_network` when its address pools are used up maps to `Conflict` (check its status). `FakeRuntime`
  counts a network in use while a running container is attached. Verify: the fake's unit tests; the Docker tests
  where Docker is there: in use, free, missing, and a name that is a prefix of another network's id removes nothing.
- [x] 2. **A container job owns its networks.** Decision 2: `ContainerJob::networks(&request) -> Vec<NetworkSpec>`,
  empty by default, its rustdoc saying why `CONTAINER_VERSION` stays. The container actor ensures each in its create
  turn before it creates the container; after its `Remove` removed the container, it removes each; `InUse` and
  `Absent` are no error; a removal's errors count from 0 and at `max_errors` it logs a warning naming the network and
  ends `Removed`; an `Unsupported`, `InvalidSpec` or `Conflict` from `ensure_network` ends the container `notStarted`
  at once with the runtime's message. Verify, on virtual time with the fake runtime, the container-runtime and
  container-actor scenarios: a retried create ensures again, removal after the container, `InUse` and `Absent`, a
  removal that keeps failing, each error that ends `notStarted`.
- [x] 3. **The run's network.** Decisions 3 and 4: `AgentContainer`'s request gains `network` (`serde(default)`) with
  `name` and `run`; the flow names it after the container's name with `-net`; its `networks` is `internal` and
  `isolated` with the label `cicada.agent-run` set to the run's address; the container attaches with the alias
  `agent`, and a request without a network keeps `Networking::None` and no networks. `AGENTS_VERSION` rises; the
  contract snapshots are regenerated (`CICADA_UPDATE_CONTRACTS=true`). `AgentRuns`' rustdoc names Docker 28 and the
  address pools. Verify: the agent-run scenarios "No way out" and "A run saved before the upgrade", the network's
  name, flags and label, the contract test.
- [ ] 4. **E2E.** The teardown of `e2e/src/lib.rs` removes the networks of its container prefix too.
  `AgentRunDockerTest`: during a command run its container is attached to its run's network and no other, a TCP
  connect to a public address with a short time-out fails, and after the run the network is gone. Verify:
  `CICADA_E2E=1 cargo test -p cicada-e2e agent_run -- --nocapture` (or the class's filter) on this Mac's Docker.
- [ ] 5. **Changelog, handoff and finishing checks.** The 0.37.0 section as above. `docs-handoff.md` as the Breakage
  section says. `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo clippy -p
  cicada-containers --all-targets --all-features -- -D warnings`; `cargo test --workspace`; `bash
  scripts/ci/feature-builds.sh`; `openspec validate sandbox-network --strict`; the E2E class `AgentRunDockerTest`.
  Commit.
