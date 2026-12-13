Verdict: not yet

## Blocking

B1. The request's `door` type (design.md, Decision 2 and Breakage). `ContainerRequest` gets `door: Option<DoorAccess>`, the sandbox's type. But `ContainerRequest` derives `JsonSchema` (container.rs), and cicada-sandbox has schemars only for its tests. That is why `sandbox-door-container` kept `DoorFile` out of its request. As written it does not compile. My pick: the request holds only `doorToken: Option<String>`, and `inputs` builds `DoorAccess` with `http://door:8080`. Second choice: a type in cicada-agents.

## Notes

1. `tests/runner.rs` runs the binary, so "a test constant" needs a knob. Pick: unit-test the wait with a short limit, with no knob. Bound each try, resolve `door` on each try, and wait after every `badInput` check.
2. A `command` run with `door`: Decision 4 says "none of this", the spec says "SHALL wait". Pick one and add a scenario. Mine: wait, with no environment. Also add scenarios for a stop while waiting and for a request without `door`.
3. Name for hosts and docs: an agent image from before 0.37.0 ends Claude Code runs `badInput` (`door` unknown), which belongs in the upgrade guide. Also name both `docs/architecture.md` rows, the rustdoc of `Outcome::RunnerFailed`, and the run's `failed` (`runnerFailed`).
4. The E2E key check proves nothing unless the fake image sets `ANTHROPIC_API_KEY`.
5. An `HTTP_PROXY` (an image's, or `sandbox-door-egress`'s) routes `http://door:8080` through that proxy. Add `NO_PROXY=door` to egress's proposal.

## Questions for the owner

Q1. A door that never became ready ends `failed` (`runnerFailed`), which reads as a runner bug to a caller deciding on a retry. Keep it? My pick: yes.

## Not checked

I ran no build or test. `ANTHROPIC_AUTH_TOKEN` on the pinned Claude Code is unchecked: the recording saw only `x-api-key`, and nothing runs the real `claude` before R1. I did not read `sandbox-door-catalog`'s full design or the E2E code.
