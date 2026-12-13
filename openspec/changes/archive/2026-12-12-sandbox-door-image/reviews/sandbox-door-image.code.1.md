---
id: sandbox-door-image.code.1
kind: code
change: sandbox-door-image
round: 1
base: 60fc416d3ee13a41ac47995507bab3cf44710946
head: 5e1706adfa7d8e16b542da97fc2f6b4902ed63ba
built-by: claude-opus-5-5
requested: 2026-12-12T21:28:07+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door-image.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Builder claude-opus-5-5, head 5e1706adfa7d8e16b542da97fc2f6b4902ed63ba on main 60fc416d. Built beside
sandbox-network (also 0.37.0; whoever lands second merges the CHANGELOG section and version places).

Tasks: all 3. 1 `--listen` takes a name: resolved once at start, duplicate addresses dropped, each bound; a name that
does not resolve or an address it cannot bind exits 2 with the cause on stderr. 2 the image target `door`:
alpine:3.25 pinned by digest, ca-certificates, user `door` (uid 10001), `/out` it owns, entrypoint `cicada-sandbox door
--in /in --out /out --listen door:8080`. 3 every version place raised to 0.37.0, docs/openapi.json regenerated, a new
`## 0.37.0 — unreleased` section with two Added entries, docs-handoff.md.

Checks: fmt; clippy -p cicada-sandbox -D warnings; cargo test -p cicada-sandbox --all-features 179 passed (door.rs 56);
scripts/ci/feature-builds.sh; cicada-examples --test docs 11, --test skill 18; openspec validate --strict; cicada-axum
openapi test 16. Docker: the image builds; /ready answers 204 through the alias `door` and a published port; nothing
answers on a second network of the container; id -u is 10001; without the alias it exits 2. Not run: cargo test
--workspace, the gate.

Departures: a new public `door::serve_all(door, Vec<TcpListener>, output, shutdown)`; `serve` keeps its signature and
calls it (not generic, to keep axum's Listener trait out of the public API). The test uses a port free on every
`localhost` address instead of `localhost:0` (port 0 gives each address its own port). The entrypoint fixes --listen
and clap takes the flag once, so listening elsewhere needs --entrypoint. The handoff puts the target in
docs/guide/agents.md "Build an agent image", where the image targets are listed, not the operations guide.

Breaking: none. Docs: handed off, no blockers.
