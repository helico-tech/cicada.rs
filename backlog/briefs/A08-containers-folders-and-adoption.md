# A08 — Containers: folders count in copy limits; adoption checks the owner

Source: audit 2026-12-24, findings 20 and 17. Confirmed by reading; not run.

## 1. Copy limits do not count folders

`crates/cicada-containers/src/copy.rs:150-170` stops a copy out of a container at a number of files and a number of
bytes. A folder returns before both checks (`if kind == EntryKind::Folder { return Ok(true); }`). A tree of a million
empty folders is read whole, on every copy and on every 2-second progress poll.

**Change.** Count 512 bytes of the read limit for each folder, which is what its tar header costs.

## 2. Two job types with nested prefixes take over each other's containers

A container's name is the prefix followed by the key, with nothing between
(`crates/cicada-containers/src/actor/mod.rs:546-560`). `create` adopts any container with its name that exists
(`actor/mod.rs:889-893`). The prefix `ci-` with the key `build-7` and the prefix `ci-build-` with the key `7` give
the same name, so one job reports, stops and removes the other's container.

**Change.** Before adopting a container, compare the labels it carries with the actor's own (the labels the
`OrphanWatch` reads: the prefix, and the actor's address if it is there). A container with other labels, or without
them, is not adopted and never stopped or removed: the start fails with a reason that names the container and says
the name is taken.

## Done when

- [ ] A test of the copy: a tree of more empty folders than the read limit allows ends with the limit's error, after
      reading no more than the limit.
- [ ] A test with `FakeRuntime`: a container with the same name and another prefix label exists; the job's start
      fails with the reason, and the other container is still there and running.
- [ ] A test: a container left by the same actor before a crash is still adopted.
- [ ] `docs/guide/containers.md` says in one sentence that a prefix must not be the start of another prefix's names,
      and what happens if it is.

## Check

```sh
cargo test -p cicada-containers --all-features
```

## Out of scope

A separator in container names: it would rename every running container.
