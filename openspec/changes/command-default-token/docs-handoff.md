# Docs handoff for command-default-token

Covers `command-default-token`; its grouped siblings `command-exit-code`, `log-empty-rust-log` and
`app-command-aliases` have their own handoffs (ADR 0083, one design, one builder).

Version: 0.32.1, with the other changes of that batch. Refresh the dependency pins of `docs/how-to/install.md` once it
is published.

## What changed

- `CommandContext::default_token(self, token: impl Into<String>) -> Self`, next to `default_server`: the token of a
  host command's requests when no `--token`, `CICADA_TOKEN` or context gives one.
- A context that gives a server but no token takes the default token. A context whose headers hold `Authorization`
  (any case) gives a token: the default never replaces the operator's own header.
- It does not change the server: `server()` resolves as without it, and the default token goes to whatever server
  resolves (`--server`, `CICADA_SERVER`, a context or `default_server`).
- A blank default token (empty after trimming) counts as none: the requests carry no `Authorization`. A non-blank one
  is sent as given.
- `Debug` of the context shows it as `***`.
- The operator commands, `resolve` and the worker over HTTP do not change.

Proof: `the_host_s_default_token_comes_after_the_flag_the_variable_and_the_context` in
`crates/cicada-app/src/config.rs` (the order, a context with a server and no token, `--server` with no context, the
context's `Authorization` header, blank tokens, `Debug`) and
`a_host_command_sends_the_host_s_default_token_only_when_no_other_token_is_given` in `crates/cicada-app/tests/cli.rs`
(a host command through `run_with` reaching a local server, which records the `Authorization` of each request).

## 1. The default token of a host command

**Where.** `docs/guide/app.md`, `Commands of the host`, the bullet **Server and token.**

**Text.** After "with `default_server` last": from 0.32.1, `ctx.default_token(token)` gives the token when no
`--token`, `CICADA_TOKEN` or context gives one, such as the token file of a local node. A context with a server and no
token takes it; a context whose headers hold `Authorization` keeps that header. It does not change the server. A blank
token counts as none, and the context's `Debug` shows it as `***`. Suggested example line, not compiled anywhere yet:

```rust
let ctx = ctx.default_server("http://127.0.0.1:8080").default_token(local_token);
if !is_loopback(&ctx.server()?) { /* do not send the local token elsewhere */ }
```

If the guide's Rust block of this section changes to show it, it is a doctest of `AppGuideDoctests`: keep it
compiling (`local_token` and the loopback check must be defined in the block, for example with hidden `#` lines).

**Caveats.** The token goes to whatever server resolves: a flag, a variable or a context can name another host than
the one the token belongs to, so a host whose token belongs to one server checks `ctx.server()` first (Factory checks
for loopback). A request to a loopback address goes through a proxy named by `HTTP_PROXY` or `ALL_PROXY` unless
`NO_PROXY` covers the host (reqwest's default), as for the operator commands. `server()` and `client()` each read the
config file; a file changed between the two calls is accepted.

## 2. The last source of the token

**Where.** `docs/guide/app.md`, `Server and credentials`, the paragraph after the table that starts "In a [command of
the host]".

**Text.** Add: `CommandContext::default_token(token)` likewise adds a last source for the token, for host commands
only: it applies only when neither `--token`, `CICADA_TOKEN` nor the context gives one, and a context header
`Authorization` counts as a token. The operator commands have no default token.

**Caveats.** As in 1.

## Blocking

None. No doctest, link, guarantee row or skill route changes; `docs/reference/cli.md` is unchanged.

## Status

Ran `cargo test -p cicada-app --all-features`, `cargo test -p cicada-examples --test docs`, `--doc` and `--test skill`
(see the batch report). The texts above are proposed; no prose is written.
