# 0112. A node without tokens refuses web pages

Date: 2026-12-24

## Status

Accepted (2026-12-24, task A12). Amends [ADR 0090](0090-serve-requires-auth.md): `--no-auth` no longer leaves the API
open to a web page. Who must give auth, and how, stays as it is there. No guarantee changes. On the wire, the `403`
`urn:cicada:problem:forbidden` gets a second cause.

## Context

ADR 0090 says how a page in the developer's browser reaches a node on loopback: with a cross-site POST, whose answer it
cannot read but whose effect it gets, and by DNS rebinding, with which it reads too. It chose tokens over a check of
`Host` and `Origin`, and left two holes. A node with `--no-auth` was open to every page, and it is what a developer
runs all day. And the app guide told a host to merge a dashboard without a login when `serve` listens on loopback,
"the safe default", which exposed that dashboard's buttons to every page.

The owner's direction is that a first run needs no setup, with containers too, so a check must let the names of
containers pass.

## Decision

- `serve` with `--no-auth` or `CICADA_NO_AUTH=true` checks every request before anything else runs: the API, the routes
  and layers of the host, WebSocket handshakes and paths without a route. Only `/ready` stays outside, as it is outside
  the token check: a probe calls it by any name, and it tells the node's id and state. No setting turns the check off.
- A request passes when `Host` holds a **local name**, `Origin` is absent or has the host and port of `Host`, and
  `Sec-Fetch-Site` is not `cross-site`. `Origin: null` is refused. The scheme is not compared, as a proxy may end TLS. A
  missing `Host` and two of them are refused. The host of an absolute request target must be local too; in HTTP/2,
  which a host can turn on, that is the `:authority`, and it stands in for `Host`.
- Rebinding needs a name that an attacker can point at the node in public DNS. Local names are those it cannot be:
  - `localhost` and names under `.localhost`: browsers resolve them to this machine themselves;
  - every IP address: there is no name to point elsewhere;
  - a name without a dot, such as `actors`, a service of Compose, or `node-1`, a machine of the local network: nobody
    can register one in public DNS;
  - a name under `.internal`, such as `host.docker.internal`: the top-level domain is reserved for private use;
  - the names of `--allowed-hosts` (`CICADA_ALLOWED_HOSTS`), for a node that is called by another name.
- One dot at the end of a name is stripped, so `localhost.` is local and `evil.example.` is not. `evil.` is refused: the
  dot makes it a top-level name of public DNS. `.local` is refused: any machine on the network can claim such a name.
- A refusal is `403` with `urn:cicada:problem:forbidden`. Its detail names the header and, for a name, the flag that
  allows it.
- A node with tokens or `App::host_auth()` runs no check of its own accord: it often has a public name, and its API is
  protected. `HttpContext::refuse_web_pages` puts the check on the routes that a host names.

## Consequences

- The check is no auth. Every program that reaches the port passes it, so `--no-auth` beyond loopback stays open to the
  network.
- What is left: someone on the same network who answers for a name without a dot (by mDNS, LLMNR or the DNS server of
  the network) can rebind that name, as can whoever runs the DNS server that answers for `.internal`. They can reach a
  node that listens beyond loopback without a browser; for one on loopback, tokens close it.
- A plain `GET` of a page to an address that is not loopback may carry neither `Origin` nor `Sec-Fetch-Site`, so it
  passes. The page cannot read the answer. A `GET` route must therefore change nothing, as in the API.
- A `--no-auth` node called by a name with a dot answers `403` until that name is allowed, to a worker over HTTP too.
- A link on another site to a dashboard of such a node is refused, and so is a page on another port of `localhost`.
