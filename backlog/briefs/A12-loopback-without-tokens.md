# A12 — A node without tokens refuses requests that come from a web page

Source: audit 2026-12-24, finding 6. Confirmed by reading. This task needs a design first.

## Problem

`docs/guide/app.md:308-337` and the rustdoc of `App::http_with` tell a host to merge its own routes, a dashboard for
example, without a check of their own "only when serve listens on loopback … the safe default". Nothing checks the
`Host` or the `Origin` of a request (`crates/cicada-axum`, `crates/cicada-app`: no such code). ADR 0090 says what
that means: a page in the developer's browser can POST to a loopback address, and can read from it through DNS
rebinding. A host that follows the guide exposes "retry" or "delete" to any page the developer opens.

The same holds for the whole API of a node started with `--no-auth`, and it will hold for the `dev` command (D02),
which is why that task waits for this one.

## Change

When a node serves without tokens, every request, to the API and to the host's routes alike, must look like it
comes from a local tool and not from a web page:

- its `Host` header names a loopback address (`localhost`, `127.0.0.1`, `[::1]`, any port) or a name the operator
  allowed with a setting;
- it carries no `Origin` header from another origin, and no `Sec-Fetch-Site: cross-site`.

A request that fails gets 403 with a problem document that says which header was refused. Requests from `curl`, the
command line, the Rust client and the terminal UI pass unchanged. A node with tokens is not changed: its API asks
for the token. But a host's own routes are still not covered by that token check, and the guide must say so
plainly, with what a host should do instead.

The design decides where the check lives (`cicada-axum` as a layer, applied by `cicada-app`), the setting's name,
and whether a node with tokens gets the check on host routes too.

## Done when

- [x] Tests against a node without tokens: a POST with `Origin: https://evil.example` is refused; a GET with
      `Host: evil.example:8080` is refused; the same requests without those headers pass; `Host: localhost:8080`
      and `Host: 127.0.0.1:8080` pass.
- [x] A test: a route the host merged with `App::http_with` is covered by the same check.
- [x] A test: a name allowed by the setting passes.
- [x] `docs/guide/app.md` and the rustdoc of `App::http_with` no longer call loopback safe by itself. They say what
      the check does, what it does not do, and what a host's routes need when the node has tokens.
- [x] The change is recorded: an amendment to ADR 0090 or a new ADR with its row.
- [x] `docs/openapi.json` and `docs/reference/cli.md` are regenerated if they changed.

## Check

```sh
cargo test -p cicada-app --all-features
cargo test -p cicada-axum --all-features
cargo test -p cicada-examples --doc --test docs
```

## Out of scope

CORS for browsers that are meant to call a node. A token scope for browsers.

## Design

**As a user sees it.** A local run needs nothing new: the check is on whenever `serve` runs with `--no-auth` or
`CICADA_NO_AUTH=true`, on every address, and there is no switch to turn it off. The names of containers and IP addresses pass. A node
reached by a name that public DNS could hold needs that name allowed:

```sh
myapp serve --store actors.db --listen 0.0.0.0:8080 --no-auth --allowed-hosts node.example.com
# or CICADA_ALLOWED_HOSTS=node.example.com
```

A host with a dashboard writes one line that holds with and without tokens:

```rust
App::new().host(ReportsActor).http_with(|router, _system, ctx| {
    if !ctx.listen.ip().is_loopback() {
        return router; // other machines could open it, and it has no login
    }
    router.merge(ctx.refuse_web_pages(dashboard()))
})
```

**The rule.** DNS rebinding needs a name that an attacker can point at the node, so the check refuses such names. The
*local names*, compared without case and without the port, are:

- `localhost` and names that end in `.localhost`;
- every IP address, v4 and v6;
- a name without a dot, such as `actors` or `node-1`: a service of Compose or a machine of the local network;
- a name that ends in `.internal`, such as `host.docker.internal`;
- the allowed hosts.

One dot at the end is stripped first, so `localhost.` is local and `evil.example.` is not. `evil.` is refused: with the
dot it is a top-level name of public DNS, not a name of the local network. `.local` is refused, as any machine on the
network can claim such a name.

A request passes when all of these hold, tested in this order:

1. `Host` is there once and holds a local name. A request target with a host (`GET http://evil/…`) is tested too.
   Over HTTP/2 that is the `:authority`, and `Host` may then be absent.
2. There is no `Origin`, or there is one and its host and port are those of `Host`. The scheme is not compared, as a
   proxy may end TLS. `Origin: null` is refused.
3. `Sec-Fetch-Site` is not `cross-site`.

**The answer** is `403` with the existing type `urn:cicada:problem:forbidden`, whose doc comment gets the second
meaning. The detail names the header and what to do: ``the Host header names `node.example.com`, which is no local
name; serve --allowed-hosts node.example.com allows it``. A `debug` line logs the refusal. Nothing is stored, and
`docs/openapi.json` stays.

**Where.** A private module `web_check` in `cicada-app`, next to `tokens`: an axum middleware that `routes()` puts
around the router after the host's functions have run. So it runs first and covers the API, `GET /health`, the host's
routes and layers, WebSocket handshakes and paths without a route. `/ready` stays outside, as it is outside every
check: a probe asks for it by the address of a container, and it tells only the node's id and state.

**`--allowed-hosts`** (`CICADA_ALLOWED_HOSTS`): names or IP addresses with commas, as `--types` takes them. A scheme, a
port, a path, a `*` or an empty entry is a usage error (exit code 2). With tokens it only feeds `refuse_web_pages`.
`worker` does not have it.

**A node with tokens or `App::host_auth()`** gets no check of its own accord: it often runs behind a public name that
the check would refuse, and its API is protected already. `HttpContext::refuse_web_pages(Router) -> Router` puts the
same check, with the same allowed hosts, on the routes a host names. The guide says: the token check never covers a
host's routes, so give them a login of their own; on loopback alone, `refuse_web_pages` keeps web pages out.

**What it does not do**, for the guide: it is no auth. Any program that reaches the port can send the headers it
likes, so `--no-auth` beyond loopback stays open to the network. A page's plain `GET` to an address other than
loopback may carry none of these headers; the page cannot read the answer, so a `GET` route must change nothing.

**What breaks.**

- A node with `--no-auth` that is called by a name with a dot, such as `node.example.com` or `mac.local`, answers `403`
  until `--allowed-hosts` names it. A `worker --server` with such a name stops on that `403`. IP addresses, the names of
  Compose services and `host.docker.internal` go on without a setting.
- A link on another site to a dashboard of a node without tokens is refused (rule 3): open it from the address bar.
- A page on another port of `localhost`, a dev server for example, cannot call the node, unless the dev server
  proxies the call and keeps `Host`.

**The record.** A new ADR, 0112, that amends 0090; the text in `docs/architecture.md`; the flag in
`docs/reference/cli.md`; notes in the app, agents and upgrade guides and in `docs/operations.md`.

**Not taken.**

- Loopback names only, as the brief said: containers and the local network would need a setting, and rebinding cannot
  use their names. What is left is someone on the same network who answers for a name without a dot.
- A public layer in `cicada-axum`: more API, and only `serve` knows that a node has no tokens.
- The check on a host's routes of a node with tokens by default: it breaks dashboards behind a proxy at the upgrade.
- A problem type of its own: a change to the wire for a refusal that a client treats as any other `403`.
- The allowed names on `App` as well: the name depends on where the node runs, so it is the operator's.
- `--allowed-hosts '*'`: it gives the hole back in one word.
