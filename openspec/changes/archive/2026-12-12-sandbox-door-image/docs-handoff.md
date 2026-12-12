# Docs handoff for sandbox-door-image

Version: 0.37.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`images/agent/Dockerfile` gains the target `door`: Alpine 3.25 pinned by digest, with `ca-certificates`, the static
`cicada-sandbox`, user `door` (uid 10001) and an `/out` it owns; its entry point is
`cicada-sandbox door --in /in --out /out --listen door:8080`. `cicada-sandbox door --listen` now takes a host name with
its port as well as an address: the door resolves it once at start and binds every address it gives; a name that does
not resolve, or an address the host does not have, exits 2 with the cause on stderr before `GET /ready` answers. The
default stays `0.0.0.0:8080`. Public item: `door::serve_all(door, listeners, output, shutdown)`, `door::serve` on
several listeners; `door::serve` is unchanged. Still no run starts the door (`sandbox-door-container`). Proven by
`a_name_binds_every_address_it_gives` and `a_name_it_cannot_use_exits_2` in `crates/cicada-sandbox/tests/door.rs`,
and by building the target and running it (Status). No guarantee row changes.

## 1. The door's image target

**Where.** `docs/guide/agents.md`, `Build an agent image`, the block of `docker build --target` lines (the design names
the operations guide; the other targets of the image are listed in this section, so it belongs next to them).
**Text.** Add the line
`docker build --target door -f images/agent/Dockerfile -t cicada-door .   # the run's door, on Alpine`
and a sentence: the `door` target runs `cicada-sandbox door` as user 10001, with CA certificates to check the upstream
and the shell, `dd` and `chmod` that secret files need. It reads `/in/door.json` and its key file, writes
`/out/usage.json`, and listens on `door:8080`: on a network where `door` is the container's alias, so the run token
works on that network only. Started elsewhere, where `door` does not resolve, it exits 2.
**Caveats.** No run starts the door yet (`sandbox-door-container`), so a host has no use for the image until then.
The entry point fixes `--listen`; to listen elsewhere, a test overrides the entry point
(`--entrypoint /usr/local/bin/cicada-sandbox ... door --in /in --out /out --listen 0.0.0.0:8080`), as `--listen` may
be given only once.

## 2. `--listen` takes a name

**Where.** `docs/guide/agents.md`, the section on the door, once a run starts it; and `docs/architecture.md`, the
`cicada-sandbox` row, if it names the door's listen address.
**Text.** `--listen` takes an address or a host name with its port. A name is resolved once at start and every
address it gives is bound, so a name with an IPv4 and an IPv6 address answers on both. A name that does not resolve,
or an address the container does not have, exits 2 before the door is ready.
**Caveats.** The name is not resolved again: a later change of its addresses is not followed.

## 3. The image in the map

**Where.** `AGENTS.md`, `Map`, the row of `images/agent/`.
**Text.** `Dockerfile` with the targets `sandbox` (the static `cicada-sandbox` alone, `FROM scratch`), `command`,
`claude-code` (Claude Code pinned) and `door` (the run's door on Alpine, listening on `door:8080`), built from the
repository root.
**Caveats.** None.

## Blocking

None.

## Status

On the branch `feat/sandbox-door-image`, based on main's `22c9f29e`. Checks run: `cargo fmt --all --check`; `cargo
clippy -p cicada-sandbox --all-targets --all-features -- -D warnings`; `cargo test -p cicada-sandbox --all-features`;
`bash scripts/ci/feature-builds.sh`; `cargo test -p cicada-examples --test docs`; `openspec validate
sandbox-door-image --strict`; `docker build --target door` and a run of the image: `GET /ready` answers 204 through the
alias `door` on its network and through a published port, nothing answers on a second network of the container, `id -u`
is 10001, and without the alias it exits 2. All three items are proposed text; no prose is written.
