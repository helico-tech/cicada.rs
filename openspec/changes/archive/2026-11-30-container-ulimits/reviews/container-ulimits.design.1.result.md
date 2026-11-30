Verdict: not yet

## Blocking

1. **No decision or scenario for a limit the kernel refuses at start** (design.md, Decision 2 and Tests; specs/container-runtime). I checked this on Docker (OrbStack, runc). `nofile` -1/-1 passes create, then start fails with 500 "error setting rlimit type 7: operation not permitted": the limit is above `fs.nr_open`. A hard limit above the daemon's own fails the same way (rootless Docker). The design lists `-1/-1` as valid for every name, and nothing says what the caller then gets. `fail` maps the error to `Other`. Fix: write it down the way `sysctls` does ("a name the kernel lacks still fails at start"). The field doc, Decision 2 and a spec scenario should say that such a limit passes create and fails `start` with Docker's error. Change the valid `-1/-1` test to use `core`.

## Notes

1. Decision 2's reason is wrong, which only makes the check more useful. Docker refuses neither an unknown name nor soft above hard at create; both pass, and the failure comes at start (`wrong rlimit value: RLIMIT_CORES`, `rlimit type 7: invalid argument`, both verified). Correct the sentence.
2. The 15 names match go-units' `ulimitNameMapping` (the CLI parser). The API passes any `RLIMIT_<UPPER>` to runc, so `as` and `CORE` work on Docker. Refusing them is fine, but the docs should name the CLI list as the source.
3. Make `Ulimit` `#[non_exhaustive]` with `Clone, Debug, PartialEq, Eq`, like `Tmpfs`/`Mount`.
4. The trait doc of `ContainerRuntime::create` (runtime.rs:29) names only sysctls. Add ulimits; the design does not list it.
5. specs/container-runtime does not say "`ContainerSpec` SHALL have `ulimits`, empty by default", and has no accepted case. The existing sysctls requirement has both.

## Questions for the owner

None.

## Not checked

The docs handoff text, the E2E on rootless Docker, and the bollard field mapping beyond `HostConfig.ulimits: Option<Vec<ResourcesUlimits>>` (bollard-stubs 1.53.1).
