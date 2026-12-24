# 0114. dev starts a node for one developer

Date: 2026-12-24

## Status

Accepted (2026-12-24, task D02). Amends [ADR 0090](0090-serve-requires-auth.md): `dev` is a second command that serves
the API, and it runs without auth because of what it is, not because of a flag. Amends
[ADR 0100](0100-a-version-per-type.md): a node built with `replace_contracts()` replaces a registration that the
version rule refuses. No guarantee and no wire format changes.

## Context

A first start took three refusals: no command, no store, no auth. Then the first change to a state type stopped the
node, because another contract at the same version is a conflict. That rule protects a fleet in a rolling upgrade. One
developer at a desk has no fleet and no data to keep, and paid for the rule at every edit.

## Decision

- A binary that hosts a type has the command `dev`. It hosts every type and serves the HTTP API on `127.0.0.1:8080`,
  with the store `.cicada/dev.db` in the current folder. It makes that folder with a `.gitignore` for all of it.
- `dev` checks no tokens: it ignores `App::tokens` and never calls the function of `App::tokens_with`. Every request
  passes the check of [ADR 0112](0112-a-node-without-tokens-refuses-web-pages.md). A layer of the host's own still
  runs; `HttpContext::dev` tells the host that it can leave it out.
- `dev` has two flags, `--listen` and `--reset`, and reads no `CICADA_…` variable. A shell set up for a deployment
  must not give its store to a node that checks no tokens and replaces contracts.
- `ActorSystemBuilder::replace_contracts()` makes the start replace every registered contract that conflicts with one
  of a hosted type: another contract at the same versions, and a lower version, as after a switch of branches. Each
  replace is one warning that names the type. The option is on the builder and not in `NodeConfig`, and `App` sets it
  for `dev` alone, so no flag, variable or host config gives it to `serve` or `worker`.
- The store has a second registration, `register_over`, that skips the version rule and is atomic like the first. S8
  holds: a claim still needs the registered hash, so a node with the replaced contract claims no more turns of the type.
- `dev` binds its address before it touches the store. A second `dev --reset` on the same address so stops before it
  deletes the store of the first.
- A binary without a command prints its help and names `dev`. It does not run it: an image that lost its command would
  serve without auth on an empty store.
- The plain `cicada` binary hosts no type and has no `dev`, as it has no `serve`.

## Consequences

- A stored state or message that no longer decodes into the new types fails its turn. The turn log names it, and
  `--reset` starts over. Cicada migrates and deletes nothing by itself.
- `PUT /types/{name}` keeps the version rule, on a `dev` node too, and a worker compares contracts before it registers.
  So a worker's changed contract still needs a higher `VERSION`.
- `dev` is a new built-in name: a host command called `dev` is refused.
- Two `dev` nodes on different ports in one folder share the store, and a `--reset` of one takes it from the other.
