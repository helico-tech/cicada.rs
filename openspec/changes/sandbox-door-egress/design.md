# Design

The door's egress half (ADR 0097, part 7): an HTTP `CONNECT` proxy for the hosts its config lists, by name and
without breaking TLS. The catalog's profiles (`sandbox-egress-catalog`) and their use by the node and the runner
(`sandbox-egress-run`) come after. Crate: `cicada-sandbox`, behind its feature `door`. Version: the unreleased one.

## Decisions

1. **The config.** `DoorFile.egress: Vec<EgressHost>`, empty by default and not written when empty, so the file
   stays format 1. `EgressHost { host, port, private }`: `host` a DNS name (letters, digits, `-` and `.`, at most 253
   characters, no IP literal, kept lowercase) or `*.` and such a name, which matches every name below it but not
   itself; `port` 1–65535, 443 by default; `private` false by default, and refused on a `*.` entry, whose names
   others may control (round 1, Q1). The door refuses a bad entry when it starts (exit 2). The check,
   `EgressHost::check`, is built without the feature `door`, as `upstream_base` is, for the catalog's own check
   (round 1, note 5). Not taken: strings with `host:port` in them, which leave no room for `private`.

2. **The proxy.** On its one listener, a `CONNECT name:port` request with `Proxy-Authorization: Basic` whose password
   is the run token (any user name, compared in constant time) is checked, answered `200`, and its connection relayed
   both ways to the address the door connected to (`hyper::upgrade`). The runner will give the token as
   `HTTPS_PROXY=http://run:<token>@door:8080`, which curl, git, npm, pip and Node's proxy agents send. A target name
   is compared lowercase without a trailing dot; it passes when any entry matches its name and port, and its private
   addresses are allowed when any such entry has `private` (round 1, note 1).

3. **The checks**, each a refusal with its rule, counted in `refusals` (which `sandbox-door-usage` copies into the
   run's end) and logged on one line as the LLM's are:
   - no `Proxy-Authorization`: `407` with `Proxy-Authenticate: Basic realm="door"`, not counted, as git first asks
     without one (round 1, note 2); another token: `407`, rule `egressToken`;
   - a target that is not `name:port`, an IP literal, or a name no entry matches with its port: `403`,
     `egressHost`;
   - more than 64 tunnels open at once: `503`, `egressBusy`;
   - none of the name's addresses is allowed: `403`, `egressPrivate`. Allowed: global unicast addresses only, by
     IANA's special-purpose registries (so never loopback, link-local with the cloud metadata address, `0/8`,
     `198.18/15`, `240/4`, multicast, documentation, NAT64 and 6to4; round 1, note 3), and with `private` also RFC
     1918, `100.64/10` and `fc00::/7`. IPv4 in IPv6 is checked as IPv4.

   Not refusals, and counted nowhere but the log: a name that does not resolve, `502`; no allowed address answering
   within the existing 10 s connect time-out, `504`. The door resolves the name itself, keeps only the allowed
   addresses and connects to them in turn, so a name cannot resolve again to another address between the check and
   the connection. Not taken: refusing a host when any of its addresses is private; connecting only to checked
   addresses is as safe and keeps a host with one internal record usable.

   Each attempt its own 10 s, at most 3 addresses; code review 1.

4. **No plain HTTP.** A request in absolute form (`GET http://…`), as a client sends through an `HTTP_PROXY`, is
   answered `403`, rule `egressPlainHttp`. Not taken: passing plain HTTP, which a profile cannot keep to its hosts
   once a redirect or a path is in play, and which TLS-only registries do not need.

5. **The usage.** `DoorUsage.egress`, written once the config lists a host or a `CONNECT` came (a reader of format 1
   takes unknown fields; round 1, B3): `tunnels` (opened), and `refusedHosts`, the count per refused name, listing
   only a name that passes `EgressHost::check`'s name rule or an IP literal, at most 32 of them (the rest counted
   under their rule only), so the file stays small and the author sees which host the profile lacks (round 1, B1).
   Tunnels are not priced and do not count against the budget; the door's stop cuts the tunnels still open after
   its grace. Not taken: an event per refused connection in the run's transcript, as the node does not follow the
   door's stream.

6. **The seam.** `Door` takes, `#[doc(hidden)]`, a function that resolves a name and one that connects to an
   address, the system's by default, so a test can resolve `10.0.0.5` and connect it to a local server. Not taken: a
   public trait, which ADR 0097 rules out for one implementation (round 1, B2).

## Tests

In `cicada-sandbox`, on loopback with the door's `serve` and the seam: a listed name (`private`, resolved to
`10.0.0.5`) passes both ways through a tunnel to a local echo server; another port, an unlisted name, an IP literal,
a wildcard's own name, a name resolved only to `10.0.0.5` without `private`, and `127.0.0.1` or `169.254.169.254`
with `private` are refused with their rules and counted; no token gets `407` uncounted, a wrong one `407` counted; the
65th tunnel gets `503`; a name that does not resolve `502`; an address that does not answer `504` on virtual time; a
`GET http://` gets `403`; `refusedHosts` stops at 32 names and lists no junk name; a bad `egress` entry and `private`
on `*.` fail `DoorFile::parse`; a file without `egress` parses and writes as before. Docker comes with
`sandbox-egress-run`.

## Breakage

None for users: new fields with defaults (`DoorFile` and `DoorUsage` are `#[non_exhaustive]`). New direct
dependencies of the feature `door`: `hyper` and `hyper-util` (already in the lock through `axum`) and `base64` (in
the workspace). Handoff: the `cicada-sandbox` row of `docs/architecture.md` (the door's proxy); the guides wait for
`sandbox-egress-run`.

## Design review

Round 1 (`sandbox-door-egress.design.1`, not yet): B1 `refusedHosts` lists only checked names; B2 the seam connects
too; B3 the error paths and the usage in the spec, `egress` written once a `CONNECT` came. Notes taken: any matching
entry's `private`, lowercase names; no `Proxy-Authorization` uncounted; global addresses only; refusals reach the
end through `sandbox-door-usage`; `EgressHost::check` outside the feature. Q1, decided in the loop: no `private` on a
wildcard.
