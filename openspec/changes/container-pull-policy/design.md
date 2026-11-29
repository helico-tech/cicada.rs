# Design

Two new `ContainerSpec` options, grouped as siblings (ADR 0083): a pull policy, so Factory's local images
(`factory/<name>:dev`) are never fetched from someone else's Docker Hub namespace, and sysctls, so its egress proxy runs
with `net.ipv4.ip_forward=0`. The container actor builds its spec in the job's code at each create and stores none of
it, so neither option touches a contract. The owner's standing autonomy for Factory's line (A1) covers these picks.

## Decisions

1. **`ContainerSpec::pull: PullPolicy`**, a `#[non_exhaustive]` enum with `IfMissing` (the default, today's behaviour),
   `Never` and `Always`. `Debug`, `Clone`, `PartialEq`, `Eq`.
2. **When it acts.** Only when `create` makes a container. `create` of a name that already has a container keeps it
   and pulls nothing, whatever the policy, as today (a repeat is safe). `Never` with a missing image fails with
   `ImageNotFound` and contacts no registry. `Always` pulls before every create that makes a container, with the same
   credentials as today, and a failed pull fails the create with the pull's error, never falling back to a local
   image: a host that asks for `Always` wants the registry's current image. Not taken: pulling at the job's start
   only (the runtime has no job; the actor calls `create` once per container anyway).
3. **`ContainerSpec::sysctls: BTreeMap<String, String>`**, empty by default, passed as Docker's `HostConfig.Sysctls`.
   No list of allowed names: which sysctls a container may set depends on the kernel and Docker. The runtimes refuse,
   with `InvalidSpec` and before any call, an empty name or a name or value with whitespace, `=` or a control
   character. A name Docker refuses (not namespaced, such as `vm.swappiness`) fails the create with `InvalidSpec`,
   Docker's 400 as mapped today; the builder checks that mapping. Values are not secret: `Debug` shows them.
4. **The fake** records both with the spec (`Call::Create`), checks decision 3's names, and models no images, so a
   pull policy changes nothing there: the docs say so.
5. **The E2E probe fix** (code review of `container-network-isolation`, note 1): the isolated-network check dials the
   first address of the subnet, which is the probe container's own. It dials the address of a second container on
   that network instead (or checks first that the dialled address is not the probe's own), and the comment says why.
6. **No ADR, no contract change.** CHANGELOG: an Added line for each; they join the 0.28.0 batch.

## E2E

`e2e/tests/suite/container_docker.rs`:
- `Never` with an image that exists nowhere (`cicada-e2e-local:missing`): `ImageNotFound`, and `docker events` (or
  the error message) shows no pull.
- `Always` with an image that exists only locally (tagged in the test from `alpine:3`, never pushed): the create fails,
  as the pull fails; with `IfMissing` the same image creates.
- `sysctls` `net.ipv4.ip_forward=0`: the container's `/proc/sys/net/ipv4/ip_forward` reads `0`. `vm.swappiness=10`:
  `InvalidSpec`.
- The probe fix of decision 5.

## Docs this breaks

None. The docs handoff asks for both options in `docs/guide/containers.md` (the spec's fields table and a short
"Local images" note on `Never`), and the fake's sentence.
