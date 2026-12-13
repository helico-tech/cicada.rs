Verdict: not yet

**Blocking**

1. **The network's name repeats across runs** (design, decision 3). An address recurs: a reused run key (a run deleted while its container runs), or two stores on one Docker (a dev node and E2E; two worktrees' E2E with the same keys). Those runs share a network, against ADR 0097's "this run only". Fix: name it after the run's saved random id, e.g. the container's own name.
2. **A failed network removal reads two ways, with no scenario** (decision 2). "Retried with the step's policy, then logged and left": a removal keeps trying (container-actor spec), the poll's policy is 7 attempts. Pick one, e.g. count it as a removal error and at `max_errors` warn and go `Removed`; add the scenario.

**Notes**

1. Upgrade: the request's new field must read old states (`Option`, `serde(default)`, none = no network); add a scenario.
2. `remove_network` should remove only the network named exactly `name`, as `inspect_network` does: Docker's delete matches id prefixes. On Docker only a running container holds an endpoint; the fake counts any attached one. Say "running" in the spec.
3. `InvalidSpec` and `Conflict` from `ensure_network` cannot heal: end `notStarted` at once.
4. Docker's default address pools hold about 30 bridge networks: one per run caps concurrent runs per daemon. Name it in the operations handoff.
5. The E2E's "cannot reach out" passes today without a network: also assert the attachment during the run; pick one probe, not "or".

**Questions**

- Q1: Do Factory's and skynet's Docker hosts run 28+? Pick: check before release.
- Q2: Raise `CONTAINER_VERSION` (every host's container types roll; its rule names only messages and state) or only `AGENTS_VERSION`? Pick: only `AGENTS_VERSION`, plus a rustdoc line on `networks`.

**Not checked:** nothing built or run; Docker's 403/409 and pool count from memory.
