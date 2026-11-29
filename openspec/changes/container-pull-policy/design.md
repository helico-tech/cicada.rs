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
   Docker accepts any name at create and fails only at start, with a 500 that maps to `Other` (checked on Docker 29.4
   by design review 1: `vm.swappiness`, `bogus.name` and an empty name all create). So both runtimes check each name
   first, before looking for an existing container or calling Docker, against the namespaced set that `runc` allows:
   `net.*`, `fs.mqueue.*`, the IPC sysctls `kernel.msgmax`, `kernel.msgmnb`, `kernel.msgmni`, `kernel.sem`,
   `kernel.shmall`, `kernel.shmmax`, `kernel.shmmni` and `kernel.shm_rmid_forced`, and `kernel.domainname`; not
   `kernel.hostname`, which clashes with the hostname Docker always sets and fails the start (code review 1). Another name, an empty one, or one with whitespace, `=` or a control character fails with
   `InvalidSpec`, so the actor ends the job as refused instead of counting a runtime error. A value may hold spaces
   (`net.ipv4.ip_local_port_range=40000 50000`); only a control character in it is refused. Values are not secret:
   `Debug` shows them. Not taken: reading Docker's start error text (fragile).
4. **The fake** records both with the spec (`Call::Create`), checks decision 3's names, and models no images, so a
   pull policy changes nothing there: the docs say so.
5. **The E2E probe fix** (code review of `container-network-isolation`, note 1): the isolated-network check dials the
   first address of the subnet, which Docker gives to the first container on an isolated network, so the refusal
   proves nothing about the host. The test shows instead what isolation means: `docker network inspect` of the
   isolated network reports no gateway, and the probe container's routing table (`/proc/net/route`) has no default
   route, only its subnet. The control on a plain internal network (reaching the host listener through its gateway)
   stays. The comment says why. A task of its own.
6. **No ADR, no contract change.** CHANGELOG: an Added line for each; they join the 0.28.0 batch.

## E2E

`e2e/tests/suite/container_docker.rs`:
- `Never` with a public image the machine does not have (`busybox` at a pinned tag, removed first if present):
  `ImageNotFound`, and the image is still absent afterwards, so nothing was pulled.
- `Always` with an image that exists only locally (tagged in the test from `alpine:3` as
  `cicada-e2e-local-only:always`, a name Docker Hub does not have; the suite already needs the registry): the create
  fails, as the pull fails; with `IfMissing` the same image creates.
- `sysctls` `net.ipv4.ip_forward=0` and `net.ipv4.ip_local_port_range=40000 50000`: the container's `/proc/sys` reads
  both back. `vm.swappiness=10`: `InvalidSpec` before Docker is called.
- The probe fix of decision 5.

## Docs this breaks

None. The docs handoff asks for both options in `docs/guide/containers.md` (the spec's fields table near line 108,
with the allowed sysctl names, and a short "Local images" note on `Never`), and the fake's sentence.
