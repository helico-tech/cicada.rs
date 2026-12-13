# Design

The door's image and its listen address (ADR 0097, part 7). Nothing starts the door yet: `sandbox-door-container`
does, and its E2E test builds this image. Split from `sandbox-door-container` after its design review 4. Version: the
next minor, after `sandbox-network`.

## Decisions

1. **The image.** A target `door` in `images/agent/Dockerfile`: `alpine` (pinned by digest) with `ca-certificates`,
   for the upstream's certificate, and the `/bin/sh`, `dd` and `chmod` that `secret_files` needs; the static
   `cicada-sandbox` of the `build` stage; user 10001; a `/out` it owns; the entrypoint `cicada-sandbox door --in /in
   --out /out --listen door:8080`. Not taken: `FROM scratch` as the `sandbox` target, which has no CA certificates
   and no shell for secret files.

2. **The door listens on a name.** `--listen` takes a host name as well as an address: the door resolves it once at
   start and binds every address it gives, so a network with IPv6 works; a name that does not resolve, or an address
   the container does not have (the bind fails), exits 2 before `/ready`. On the run's network Docker resolves the
   alias `door` to the door's address there, so the run token works on that network only. Not taken: the default
   `0.0.0.0:8080`, which serves every network of the container, the egress network included.

## Tests

`cicada-sandbox` (`tests/door.rs`): `--listen localhost:0` binds every address `localhost` gives and answers `/ready`
on each; a name that does not resolve exits 2 with the cause; a name that resolves to an address the host does not
have (as `192.0.2.1`, TEST-NET-1) exits 2. The image: built by the finishing checks with `docker build --target door`,
run with a `door.json` and a key in a mounted `/in`, it answers `GET /ready` as user 10001.

## Breakage

- None: a new image target, and `--listen` takes what it took before.
- Handoff: the image target in the operations guide; the `images/agent/` row of `AGENTS.md`'s map.
