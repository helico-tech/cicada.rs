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

- [ ] Tests against a node without tokens: a POST with `Origin: https://evil.example` is refused; a GET with
      `Host: evil.example:8080` is refused; the same requests without those headers pass; `Host: localhost:8080`
      and `Host: 127.0.0.1:8080` pass.
- [ ] A test: a route the host merged with `App::http_with` is covered by the same check.
- [ ] A test: a name allowed by the setting passes.
- [ ] `docs/guide/app.md` and the rustdoc of `App::http_with` no longer call loopback safe by itself. They say what
      the check does, what it does not do, and what a host's routes need when the node has tokens.
- [ ] The change is recorded: an amendment to ADR 0090 or a new ADR with its row.
- [ ] `docs/openapi.json` and `docs/reference/cli.md` are regenerated if they changed.

## Check

```sh
cargo test -p cicada-app --all-features
cargo test -p cicada-axum --all-features
cargo test -p cicada-examples --doc --test docs
```

## Out of scope

CORS for browsers that are meant to call a node. A token scope for browsers.
