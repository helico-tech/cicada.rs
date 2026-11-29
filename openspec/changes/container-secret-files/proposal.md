# Proposal

## Why

Factory runs every container hardened: `read_only_root` and a `tmpfs` at `/tmp`. It must give a container one or two
secret files (an LLM gateway key, a GitLab token). In 0.26.0 `copy_in` writes only below a writable volume or bind
mount, never on a tmpfs or the read-only root, so the secrets sit on a named volume on the Docker machine's disk while
the container runs, and stay there when the volume's removal fails. Factory asked for this on 2026-11-29 (its issue
0035, stories 0009/08 and 0009/09).

## What Changes

- A container can get small secret files (a few KiB each) on a tmpfs before its command runs, with a mode such as
  0400 and owned by the container's user. They never land on disk and are gone with the container.
- `FakeRuntime` records them; the container actor passes them from a job's spec.

To decide in the design: the shape (a `ContainerSpec` field such as `secret_files`, or `copy_in` allowed onto a
declared tmpfs); how Docker gets the bytes there without writing them to disk (a tmpfs mount plus a copy before start,
or a wrapper entrypoint); owner and mode on a tmpfs; size limits; how `Debug`, logs and errors keep the contents out
(as `CopyFile` already does); the container actor's contract if the job spec carries them.

## Out of scope

- Secret stores (Vault and the like) and rotating a secret in a running container.
- Docker swarm secrets.

## Order

After `work-id-header`. Before `container-network-inspect`.

## Impact

Crates: cicada-containers.

`crates/cicada-containers/src/spec.rs`, `src/docker/`, `src/fake.rs`, the container actor and its contract; an E2E
check against a real daemon. Docs handoff: the containers guide's secret files section.
