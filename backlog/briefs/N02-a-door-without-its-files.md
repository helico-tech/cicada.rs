# N02 — An agent run survives a kill while its door starts

Source: the proof of agent runs in the stock server, 2026-12-27.

## Problem

A node that is killed just after Docker created a run's door, and before the door got its secret files, loses the run.
Seen 3 of 3 times with a runner killed at that moment: the door exits 1 with "the secret files did not arrive", the
agent waits its 5 minutes for the door, and the run ends after 335 s as `failed` with the reason `door`. There is one
container and one end, but the run did no work and could simply have started again. It is how
[secret files](../../docs/guide/containers.md) work today and does not depend on where the runner is.

## Change

- A container job with secret files whose container ended because the files never arrived is started again, as its
  command never ran. The end of a command that did run is never repeated.
- A run whose door ended ends soon after, and does not wait for the agent's time to reach the door. (Dropped,
  2026-12-27: to stop the agent at the end of its door lost the result of agents that needed the door no more, and left
  a door that could not end when its agent was deleted.)

## Done when

- [x] A test with `FakeRuntime`: a node lost between the start and the write of the files, and the job runs its command
      once.
- [x] The same against Docker, in the E2E class of the agent runs: a kill at that moment, and the run completes.
- [ ] A door that ends for another reason ends the run within seconds, with the door's reason. (Dropped, see Change: the
      agent waits its 5 minutes, as before.)
- [x] `docs/guide/containers.md` and `docs/guide/agents.md` say what happens now.

## Check

```sh
cargo test -p cicada-containers --all-features
cargo test -p cicada-agents
CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e -- --nocapture
cargo test -p cicada-examples --test docs
```

## Out of scope

A retry of a run whose agent started.
