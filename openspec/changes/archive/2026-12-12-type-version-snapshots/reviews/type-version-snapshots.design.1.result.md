Verdict: not yet

## Blocking

B1. Container jobs are left out. Impact names `cicada-containers`; the design says nothing about it. `ContainerActor<J>` is the other host-named type whose state Cicada writes (changed by ADR 0065, 0066, 0085). `ContainerJob` has no `VERSION`, so a host's snapshot update then fails with "raise VERSION to 2", which it cannot do, and a Cicada change to `ContainerState` still needs a stop. Do: the flow pattern (`ContainerJob::VERSION`, a base constant at 0, `check_fixture` in `crates/cicada-containers/tests/actor.rs` through `version_problem`), or drop the crate and name containers out of scope.

B2. `JOURNAL_VERSION` is too narrow (decision 4): "what a flow's state holds besides input and output". `flow-keep`, next in order, changes `FlowMsg`, not the state. Define it as Cicada's whole part of a flow's contract, and consider a name that says so (`FLOW_VERSION`): a public constant is hard to rename.

B3. Error paths without a scenario (`specs/test-support`): one number higher and one lower; a ready-made reference changed at equal numbers, refused with update (decision 3).

## Notes

1. "Nothing breaks" is not true for hosts: `CICADA_UPDATE_CONTRACTS=true` no longer rewrites a changed contract at the same version. Name it in the changelog and the upgrade-guide handoff, and `skills/cicada/SKILL.md` section 6.
2. "Both numbers at least the recorded ones" (spec, decision 2) also covers equal numbers; write "none lower, one higher". ADR 0100 and the `type-versions` spec word the registry rule the same way.
3. Proposal: each ready-made actor declares its `VERSION`; design: keeps the default. Say which.
4. `version_problem` becomes public API of `cicada-test` but is in no spec.

## Questions for the owner

- B1: containers here, or a follow-up?

## Not checked

Nothing built or run; `type-versions` is not built, so `Contract` versions were judged from its design. `openspec validate --strict` passes.
