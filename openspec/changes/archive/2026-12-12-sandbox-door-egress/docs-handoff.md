# Docs handoff for sandbox-door-egress

Version: 0.37.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-sandbox door` also serves an HTTP `CONNECT` proxy for the hosts its config lists (ADR 0097, part 7), by name
and port, without breaking TLS. No node writes these hosts yet and no runner sets the proxy variables
(`sandbox-egress-catalog`, `sandbox-egress-run`), so nothing a user runs changes; nothing breaks, as the new fields
have defaults and `door.json` and `usage.json` stay format 1.

Public items, all in `cicada_sandbox::door`: `DoorFile.egress: Vec<EgressHost>` and `DoorFile::egress(host)`;
`EgressHost` (`host`, `port`, `private`; `new`, `port`, `private`, `check`, `matches`) and `EGRESS_PORT` (443), built
without the feature `door`; `DoorUsage.egress: Option<EgressUsage>` with `EgressUsage` (`tunnels`, `refused_hosts`)
and `REFUSED_HOSTS` (32); `TUNNELS` (64). `Door::with_seam` is `#[doc(hidden)]`, for tests only.

Proven by `crates/cicada-sandbox/tests/egress.rs` (12 tests, on loopback through the seam to a local echo server),
the unit tests of `src/door/egress.rs` (the name rule, the wildcard, the addresses) and `src/door/proxy.rs` (the
token, the target), and the doc example of `EgressHost`. Checked by hand with curl 8 through the binary
(`curl -x http://run:<token>@127.0.0.1:<port> https://example.com/`: 200; a wrong token, another host and
`http://` refused). No guarantee row changes.

## 1. The door's proxy in the architecture

**Where.** `docs/architecture.md`, the `cicada-sandbox` row, with the door's sentences that the `sandbox-door`,
`sandbox-door-budget` and `sandbox-door-llm` handoffs give.
**Text.** Add after the door's budget: on the same listener the door is an HTTP `CONNECT` proxy for the hosts its
config's `egress` lists (`EgressHost`: an exact DNS name or `*.` and a name for the names below it, a port, 443 by
default, and `private`), with the run token as the password of `Proxy-Authorization: Basic`. It never reads the
tunnel's bytes, so TLS stays end to end. It resolves each name itself and connects only to the addresses it checked:
global unicast addresses by IANA's special-purpose registries, and RFC 1918, `100.64.0.0/10` and `fc00::/7` only for
an entry with `private`, which a `*.` entry cannot have. It refuses IP addresses, unlisted names and ports, plain HTTP
and a 65th tunnel at once, counting each by its rule (`egressHost`, `egressPrivate`, `egressPlainHttp`,
`egressBusy`, `egressToken`), and keeps the tunnels it opened and the names it refused (at most 32) in `usage.json`'s
`egress`. Tunnels are not priced and do not count against the budget; the stop cuts those still open after its
5-second grace.
**Caveats.** Nothing writes `egress` into a run's `door.json` until `sandbox-egress-run`; until then a run's agent
reaches no host besides the LLM.

## 2. The crate in the map

**Where.** `AGENTS.md`, `Map`, the row of `crates/cicada-sandbox`.
**Text.** The module `door` holds also `egress` (`EgressHost` and its rule, always built; the allowed addresses behind
the feature `door`) and, behind the feature `door`, `proxy` (the `CONNECT` proxy and its tunnels).
**Caveats.** None.

## 3. The agents guide

**Where.** `docs/guide/agents.md`, the section on the door.
**Text.** None yet: the guide's text on egress waits for `sandbox-egress-run`, when a run's profile reaches the door
and the runner sets `HTTPS_PROXY`. The facts for it then: a client sends `CONNECT` with the token in the proxy URL
(`HTTPS_PROXY=http://run:<token>@door:8080`, which curl, git, npm, pip and Node's proxy agents send); `407` without
it; `403` for a host the profile lacks, whose JSON error's message says why, such as `the door refuses:
registry.example.com:443 is not a host the run may reach`, without the rule's name: the rule (`egressHost`,
`egressPrivate`, …) is counted only in `usage.json`'s `refusals`, and the name in its `egress.refusedHosts`; `502` for
a name that does not resolve and `504` when none of its first 3 allowed addresses answers, each within 10 seconds,
neither counted; `http://` through the door is always refused. The door looks each name up as absolute (with a
trailing dot), so the container's search domains are never tried.
**Caveats.** No credentials for these hosts are passed (ADR 0097: not in the first version). Every request in absolute
form is refused before the door routes it, its own `GET /ready` and `POST /v1/messages` included: a client must reach
the door's own endpoints directly, never through its proxy, so `sandbox-egress-run` sets `NO_PROXY` to the door's
host (as its proposal says) beside `HTTPS_PROXY`.

## Blocking

None.

## Status

Ran on the branch: `cargo fmt --all --check`, `cargo clippy -p cicada-sandbox --all-targets --all-features -- -D
warnings`, `cargo test -p cicada-sandbox --all-features`, `cargo check -p cicada-sandbox --no-default-features`,
`bash scripts/ci/feature-builds.sh` and `openspec validate sandbox-door-egress --strict`; results in the builder's
report. Items 1 and 2 are proposed text for the docs session; item 3 is facts for later prose. No protected file was
edited.
