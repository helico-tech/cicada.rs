Verdict: not yet

## Blocking

1. **A host cannot build a `NetworkInfo`.** design.md, Decision 2: the struct is `#[non_exhaustive]` and has no constructor. Outside the crate, nobody can create one. So a host's own runtime (the guide's "Write or wrap a runtime") and a host's test double can never implement `inspect_network`. `RuntimeInfo` has `new`/`with_id` for exactly this reason, and `NetworkSpec` has `new`. Fix: add `NetworkInfo::new(name)` with both flags false and no labels, like `NetworkSpec::new`. The fields stay public so a caller can set them after `new`.

2. **The change contradicts itself about `ensure_network`.** proposal.md, Out of scope, says `ensure_network` does not change. design.md, Decision 4, says `ensure_network`'s lookup uses the same mapping, and that mapping reports `isolated` false below API 1.48. Today, on an old daemon, `ensure_network` of a non-isolated spec gets `Conflict` when the existing network shows both gateway modes. With the shared mapping it gets `Ok`. That is a behaviour change with no scenario. Fix: share only the exact-name match and `map::network_flags`, and apply the version rule only in `inspect_network`, so `ensure_network` stays as it is. (The other way: name the change and add a scenario.)

## Notes

1. Fake: name both `Call::InspectNetwork(name)` and `Method::InspectNetwork`. Without the `Method` variant, a host cannot script a failure through `fail_next`/`fail_always`.
2. The id-prefix scenario needs a place to be tested. Either the map function takes the name and does the exact match, so a unit test covers it, or the E2E section adds that step. Today it lists neither.
3. Trait doc: one line for the error paths. A down daemon gives `DaemonUnavailable`. Any other Docker error, such as an ambiguous name, gives `Other`, so a check like Factory's fails closed.
4. Docs handoff: `docs/guide/containers.md` "Write or wrap a runtime" lists the calls that have defaults, and the calls a wrapper must forward. Both lists need `inspect_network`, or a wrapper around `DockerRuntime` answers `Unsupported`.

## Questions for the owner

None.

## Not checked

- I did not run Docker. The claim that an old daemon shows the gateway options it does not implement comes from design review 1 of `container-network-isolation`, and I did not check it again.
- bollard's `NetworkInspect` label type.
- The design of `container-secret-files`. I only checked that it adds its own trait method and does not touch networks.
