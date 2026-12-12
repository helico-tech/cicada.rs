# Design

The door's egress half (ADR 0097, part 7): an HTTP `CONNECT` proxy for the hosts its config lists, by name and
without breaking TLS. The catalog's profiles (`sandbox-egress-catalog`) and their use by the node and the runner
(`sandbox-egress-run`) come after. Crate: `cicada-sandbox`, behind its feature `door`. Version: the unreleased one.

## Decisions

1. **The config.** `DoorFile.egress: Vec<EgressHost>`, empty by default and not written when empty, so the file
   stays format 1. `EgressHost { host, port, private }`: `host` a DNS name (lowercase letters, digits, `-` and `.`,
   at most 253 characters, no IP literal) or `*.` and such a name, which matches every name below it but not itself;
   `port` 1–65535, 443 by default; `private` false by default. The door refuses a bad entry when it starts (exit 2).
   Not taken: a list of strings with `host:port` in them, which leaves no room for `private`.

2. **The proxy.** On its one listener, a `CONNECT name:port` request with `Proxy-Authorization: Basic` whose password
   is the run token (any user name, compared in constant time) is checked, answered `200`, and its connection relayed
   both ways to the address the door connected to (`hyper::upgrade`). The token goes there as the runner will give
   it: `HTTPS_PROXY=http://run:<token>@door:8080`, which curl, git, npm, pip and Node's proxy agents send.

3. **The checks**, each a refusal with its rule, counted in `refusals` and logged on one line as the LLM's are:
   - no or another token: `407` with `Proxy-Authenticate: Basic`, rule `egressToken`;
   - a target that is not `name:port`, an IP literal, or a name no entry matches with its port: `403`,
     `egressHost`;
   - the name resolves to no address, or does not resolve: `502`, `egressResolve`;
   - none of its addresses is allowed: `403`, `egressPrivate`. Never allowed: loopback, link-local (the cloud
     metadata address among them), unspecified, multicast, broadcast and documentation ranges. Allowed only with
     `private`: RFC 1918, shared (100.64/10), unique local (`fc00::/7`). IPv4 in IPv6 is checked as IPv4;
   - more than 64 tunnels open at once: `503`, `egressBusy`.

   The door resolves the name itself, keeps only the allowed addresses and connects to them in turn, each within the
   existing 10 s connect time-out (`504` when none answers, not a refusal), so a name cannot resolve again to
   another address between the check and the connection. Not taken: refusing a host when any of its addresses is
   private; connecting only to checked addresses is as safe and keeps a host with one internal record usable.

4. **No plain HTTP.** A request in absolute form (`GET http://…`), as a client sends through an `HTTP_PROXY`, is
   answered `403`, rule `egressPlainHttp`. Not taken: passing plain HTTP, which a profile cannot keep to its hosts
   once a redirect or a path is in play, and which TLS-only registries do not need.

5. **The usage.** `DoorUsage.egress`, written only when the config has hosts: `tunnels` (opened), and
   `refusedHosts`, the count per refused name, at most 32 names (the rest counted under their rule only), so the
   author sees which host the profile lacks. Tunnels are not priced and do not count against the budget; the door's
   stop cuts the tunnels still open after its grace. Not taken: an event per refused connection in the run's
   transcript, as the node does not follow the door's stream.

## Tests

In `cicada-sandbox`, on loopback with the door's `serve`: a listed name passes both ways through a tunnel to a local
TCP echo server (its entry `private`, as loopback is never allowed, so the test resolves a name the test controls
through a resolver seam: `Door` takes its resolver, the system's by default); another port, an unlisted name, an IP
literal, a wildcard's own name, a name that resolves only to `10.0.0.1` without `private`, and `127.0.0.1` with
`private` are refused with their rules and counted; a wrong or missing token gets `407`; the 65th tunnel gets `503`;
a `GET http://` gets `403`; `refusedHosts` stops at 32 names; a bad `egress` entry fails `DoorFile::parse`; a file
without `egress` parses and writes as before. Docker comes with `sandbox-egress-run`.

## Breakage

None for users: new fields with defaults (`DoorFile` and `DoorUsage` are `#[non_exhaustive]`). New direct
dependencies of the feature `door`: `hyper` and `hyper-util` (already in the lock through `axum`) and `base64` (in
the workspace). Handoff: none for the guides yet; `sandbox-egress-run` hands off the user's side.
