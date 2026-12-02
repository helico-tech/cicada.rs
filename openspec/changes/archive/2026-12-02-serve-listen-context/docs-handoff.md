# Docs handoff for serve-listen-context

Version: 0.29.3. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-app` gets `App::http_with(|router, system, ctx| …)`. It works as `App::http`, and also gives the function an
`HttpContext` (`cicada_app::HttpContext`): `listen`, the address `serve` is bound to, and `token_check`, whether
`serve` checks the tokens of `--tokens-file` or `CICADA_TOKENS_FILE`. `listen` is the bound address, so
`--listen 127.0.0.1:0` gives the real port, the one `Listening on http://…` prints. The type is `#[non_exhaustive]`
with public fields: hosts read it, only `App` builds it, and fields may be added later. Functions of `App::http` and
`App::http_with` apply in the order of the calls. `App::http` is unchanged. Neither runs in a `worker`.

Proved by `http_with_sees_the_bound_address_of_port_0`, `http_with_sees_whether_serve_checks_tokens` and
`http_and_http_with_apply_in_the_order_of_the_calls` in `crates/cicada-app/tests/app.rs`, and the doctest of
`App::http_with` in `crates/cicada-app/src/lib.rs`.

## 1. Routes that only loopback may open

**Where.** `docs/guide/app.md`, `Run it as a binary`, next to the bullet `With App::http.` under the token check.
**Text.** From 0.29.3, `App::http_with` gives the host's function an `HttpContext` as a third argument: `ctx.listen`,
the address `serve` is bound to (the real port when `--listen` asks for port 0), and `ctx.token_check`, whether the
tokens file is on. The tokens file never checks routes the host merges, and a browser page load cannot send a bearer
token. So a host that merges routes without a check of its own, such as a dashboard, merges them only when `serve`
listens on loopback:

```rust
App::new().http_with(|router, _system, ctx| {
    if ctx.listen.ip().is_loopback() { router.merge(dashboard()) } else { router }
})
```

It is compiled from the doctest of `App::http_with` in `crates/cicada-app/src/lib.rs`; as a guide block it needs a
`dashboard()` stub and `use cicada_app::App;` hidden lines, and the hosted type of the other `App` examples.

Functions of `App::http` and `App::http_with` apply in the order of the calls: a layer added by one covers the routes
the other added before it.
**Caveats.** `is_loopback()` is false for `0.0.0.0`, `::` and `::ffff:127.0.0.1`. A node that listens on every
interface, as in a container that publishes a port, gets no such routes: the safe default. `listen` says where
`serve` is bound, not who connects: behind a local proxy every peer is loopback, and the context has no per-request
peer address. `token_check` says nothing about the host's own layers. `HttpContext` cannot be built outside `App`;
test the host's rule as a function of a `SocketAddr`.

## Blocking

None.

## Status

Ran `cargo test -p cicada-examples --test docs` (11 passed), `--doc` (59 passed) and `--test skill` (18 passed). The
text above is proposed; no protected prose is written yet.
