# Docs handoff for container-pull-policy

Version: 0.28.0, in the unreleased batch. Refresh the dependency pins of `docs/how-to/install.md` once it is
published.

## What changed

- `ContainerSpec::pull: PullPolicy` (`cicada_containers::PullPolicy`, `#[non_exhaustive]`): `IfMissing` (the default,
  today's behaviour), `Never`, `Always`. It acts only when `create` makes a container; `create` of a name that already
  has a container keeps it and pulls nothing, whatever the policy.
  - `Never`: a missing image fails `create` with `ImageNotFound` (message `create <name>: image <image> is not on the
    machine, and the pull policy is never`); no registry is contacted.
  - `Always`: every create that makes a container pulls first, with the same credentials as today; a failed pull fails
    the create with the pull's error (`ImageNotFound` or another kind, message `pull <image>: …`), never falling back to
    the local image.
- `ContainerSpec::sysctls: BTreeMap<String, String>`, empty by default, passed as Docker's `HostConfig.Sysctls`.
  Allowed names, the namespaced set that `runc` sets per container: `net.*`, `fs.mqueue.*`, `kernel.msgmax`,
  `kernel.msgmnb`, `kernel.msgmni`, `kernel.sem`, `kernel.shmall`, `kernel.shmmax`, `kernel.shmmni`,
  `kernel.shm_rmid_forced`, `kernel.domainname` (not `kernel.hostname`: Docker sets the hostname itself, and that
  sysctl fails the start). A name in the set that the kernel lacks (`net.bogus`) still fails only at start. Both
  runtimes fail `create` with `InvalidSpec`
  first, before looking for an existing container or calling Docker, for another name, an empty one, one with
  whitespace, `=` or a control character, or a value with a control character. A value may hold spaces
  (`net.ipv4.ip_local_port_range` = `40000 50000`). Values are not secret: `Debug` shows them.
- `FakeRuntime` models no images, so `pull` changes nothing there; it checks the sysctls as Docker does and keeps both
  fields with the spec (`Call::Create`).
- The container actor builds its spec in the job's code, so neither field touches a contract.

Proof: unit tests in `crates/cicada-containers/src/spec.rs` (default, each allowed name, refused names and values),
`src/fake.rs` (a bad sysctl makes nothing and is recorded; both fields kept) and `src/docker/map.rs` (the pull step of
each policy, `HostConfig.Sysctls`); the E2E class `ContainerDockerTest`: `never_fails_on_a_missing_image_and_pulls_nothing`,
`always_pulls_so_a_local_only_image_fails_and_if_missing_uses_it`,
`sysctls_reach_the_container_and_a_refused_one_makes_nothing`. The isolation test
`an_isolated_network_keeps_containers_from_reaching_the_host` now checks that the isolated network has no gateway and
its container has a route to its subnet only (test-only change, nothing for users).

## 1. The pull policy and sysctls among the spec's fields

**Where.** `docs/guide/containers.md`, `Runtime calls`: the `create(&spec)` row of the table, and the paragraph that
starts `ContainerSpec::new(name, image) has public fields`.

**Text.** In the table row: `Creates the container spec.name, pulling a missing image as its pull policy says; keeps
an existing container of that name without comparing it or pulling`. After the hardening sentence of the paragraph:

> `pull` (from 0.28.0) says when `create` pulls the image of a container it makes: `PullPolicy::IfMissing` (the
> default) only when the machine lacks it, `Never` not at all (a missing image is `ImageNotFound`), `Always` before
> every create that makes one (a failed pull fails the create; the local image is never used instead). A create of an
> existing container pulls nothing. `sysctls` (from 0.28.0) sets namespaced kernel parameters, such as
> `spec.sysctls.insert("net.ipv4.ip_forward".into(), "0".into())`: `net.*`, `fs.mqueue.*`, the IPC sysctls
> (`kernel.msgmax`, `kernel.msgmnb`, `kernel.msgmni`, `kernel.sem`, `kernel.shmall`, `kernel.shmmax`, `kernel.shmmni`,
> `kernel.shm_rmid_forced`) and `kernel.domainname`; set the hostname with Docker, not `kernel.hostname`. Any other name, or a name or value Docker
> cannot take, fails `create` with `InvalidSpec` before anything is made. A value may hold spaces; values are not
> secret.

**Caveats.** Docker itself accepts any sysctl name at create and fails only at start; the runtime's check moves that
refusal to `create`. Host sysctls (such as `vm.*`) cannot be set per container.

## 2. Local images

**Where.** `docs/guide/containers.md`, after `### Private images` (a short new paragraph or `### Local images`).

**Text.** An image built on the machine, such as `factory/proxy:dev`, has a name that a public registry may hold for
someone else's image: with the default `IfMissing`, a fresh machine without it pulls that image from Docker Hub's
`factory` namespace and runs it. Set `spec.pull = PullPolicy::Never` for local images: a missing one then fails
`create` with `ImageNotFound`, and no registry is contacted. Use `Always` when a tag such as `:latest` must be the
registry's current image at every create.

## 3. The fake

**Where.** `docs/guide/containers.md`, `Test with the fake`, the paragraph before the table.

**Text.** Add: the fake models no images, so a pull policy changes nothing there; it refuses the same sysctls as the
Docker backend.

## Blocking

None. No guide doctest builds a `ContainerSpec` with a struct literal; the new fields have defaults in
`ContainerSpec::new`.

## Status

The three items are proposed text; no protected prose is written. Checks run: `cargo fmt --all --check`; `cargo clippy
-p cicada-containers -p cicada-e2e --all-targets --all-features -- -D warnings`; `cargo test -p cicada-containers
--all-features` (361 passed, 0 failed); `cargo check -p cicada-containers` with no feature, `docker` and `testing`;
`CICADA_E2E=1 CICADA_E2E_ONLY=ContainerDockerTest cargo test -p cicada-e2e` on Docker 29.4 (41 passed, 0 failed);
`cargo test -p cicada-examples --test docs` (11 passed); `openspec validate container-pull-policy --strict` (valid).
