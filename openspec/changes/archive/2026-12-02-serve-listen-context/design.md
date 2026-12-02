# Design

A host that merges routes through `App::http` cannot see where `serve` listens, so it cannot decide whether routes
the tokens file does not check (ADR 0087) are safe to merge. This change hands it that address. The owner approved
the shape (S1) on 2026-12-02; the rest are my picks under the standing autonomy for Factory's asks.

## Decisions

1. **A second method, `App::http_with`.** `f: impl FnOnce(Router, &ActorSystem, &HttpContext) -> Router + Send +
   'static`. `App::http` stays and keeps its meaning; both push into the one list, so functions of both methods apply
   in the order of the calls. Not taken: a third argument on `App::http` (breaks every host's closure for one user);
   `ConnectInfo` per request (answers another question, and a local proxy makes every peer loopback).

   ```rust
   App::new("factory").http_with(|router, _system, ctx| {
       if ctx.listen.ip().is_loopback() { router.merge(dashboard()) } else { router }
   })
   ```
2. **`HttpContext`, `#[non_exhaustive]` with public fields**, at the crate root (`cicada_app::HttpContext`):
   `listen: SocketAddr` and `token_check: bool`. Readable as plain fields, not built outside the crate, and a field
   can be added later without a break. It derives `Debug` and `Clone`, not `Copy`, so a later field that is not `Copy`
   breaks nobody. No public constructor: a host tests its rule as a function of a `SocketAddr`. Not taken: getters
   (more code for two values); a field holding the tokens (they are hashes nobody else reads).
3. **`listen` is the bound address**, `TcpListener::local_addr()`, not the setting: `--listen 127.0.0.1:0` gives the
   real port, the same address `serve` prints in `Listening on http://…`. `serve` already binds before it builds the
   routes; the call to `local_addr` moves up to just after the bind, so a failure there closes the store before the
   node is built, as a failed bind does. Not taken: the setting (port 0 would show as 0).
4. **`token_check` is true when `serve` runs with `--tokens-file` or `CICADA_TOKENS_FILE`**, so the API behind it
   checks tokens. Factory asked for it next to `listen`. Its rustdoc says that routes a host merges are never checked
   by it (ADR 0087), and it says nothing about the host's own layers.
5. **No helper such as `is_loopback()`.** `ctx.listen.ip().is_loopback()` is one line of std, and what counts as
   safe is the host's rule. `0.0.0.0` and `::` are not loopback, which is the safe answer.
6. **Serve-only, as `App::http`.** A worker serves no HTTP and runs neither method; the context exists only in
   `serve`.

## Code

`node.rs`: `HttpFn` becomes `Box<dyn FnOnce(Router, &ActorSystem, &HttpContext) -> Router + Send>`; `routes` takes
the context and passes it to each function. `App::http` wraps its closure as `move |r, s, _| f(r, s)`. `serve` reads
`local_addr` after the bind and builds the context from it and `tokens.is_some()`. The unit test in `node.rs` that
calls `routes` passes a context. The rustdoc of `App::http` points to `App::http_with`.

## Tests

In `crates/cicada-app/tests/app.rs` (sockets, as the other `App::http` tests): with `--listen 127.0.0.1:0`, the
context's `listen` equals the printed address and has a port other than 0; `token_check` is false without a tokens
file and true with one; `http` and `http_with` apply in the order of the calls (a route of one, a layer of the other).

## Docs this breaks

None: the change is additive. The handoff asks for a paragraph in `docs/guide/app.md` next to `App::http`, with the
example of decision 1, and the line that the tokens file does not cover merged routes, so a host checks `listen`
before it opens routes without its own check. It names the edges: `0.0.0.0`, `::` and `::ffff:127.0.0.1` are not
loopback by `is_loopback()`, so a container that publishes a port gets no such routes, the safe default.

## Review

Design review 1: ready, no blocking findings. Taken: no `Copy`, the pointer from `App::http`, the edges in the
handoff, the rustdoc of `token_check`. Kept: `token_check` (Factory asked for it); the ADDED requirement (it adds the
order across two methods, the existing one stays as is). Q1, no constructor for host tests: accepted.
