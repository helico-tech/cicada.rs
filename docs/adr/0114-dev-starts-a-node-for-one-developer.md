# 0114. dev starts a node for one developer

Date: 2026-12-24

## Status

Accepted (2026-12-24, task D02). Amends [ADR 0090](0090-serve-requires-auth.md): `dev` is a second command that serves
the API, and it runs without auth because of what it is, not because of a flag. Amends
[ADR 0100](0100-a-version-per-type.md): a node built with `replace_contracts()` replaces a registration that the
version rule refuses. Task D04 added the part [Workers over HTTP](#workers-over-http) before the first release with
`dev`: `GET /types` gets a field. No guarantee changes.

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
- A worker over HTTP gets the same from a `dev` node, see below.
- A binary without a command prints its help and names `dev`. It does not run it: an image that lost its command would
  serve without auth on an empty store.
- The plain `cicada` binary hosts no type and has no `dev`, as it has no `serve`.

### Workers over HTTP

A worker compares its contracts with `GET /types` before it registers the first one (ADR 0100), so it refused a changed
contract by itself. For a developer of TypeScript, who has only a worker, `dev` was no help.

- `GET /types` answers `"replacesContracts": true` on a node built with `replace_contracts()`. Any other node leaves the
  field out, so absent means no, as from an older server.
- `ActorSystem::register_contract`, and so `PUT /types/{name}`, replaces there as a start does, with the same warning,
  whoever calls it. On any other node it keeps the version rule.
- A worker that reads `true` registers without comparing first. Otherwise it checks all its types first, as before.
  Reading the field is no duty: a worker that ignores it refuses by itself. So W1 to W12 of
  [ADR 0089](0089-rules-for-a-worker-over-http.md) stay as they are.
- A type that the node itself hosts with another contract keeps the version rule, and the `409` says that the node hosts
  it. A replace would half work: the node's handler would get no more turns, and its old decoder would still check
  creates and sends. The worker learns this only from the `PUT`, so types before it may be replaced already.
- A worker with a replaced contract gets `contractMismatch` and stops, as after a raise of the version. Its error
  says that the contract was replaced after it started.
- `TurnSource::list_types` returns the types and the field together (`SourceTypes`). A method of its own with a default
  would let a source that wraps another lose the answer without an error.

## Consequences

- A stored state or message that no longer decodes into the new types fails its turn. The turn log names it, and
  `--reset` starts over. Cicada migrates and deletes nothing by itself.
- Any client's `PUT /types/{name}` replaces a contract on a `dev` node, not only a worker's.
- Two workers with different code that start again by themselves replace each other's contract in turn. Each time is a
  warning in the node's log.
- `dev` is a new built-in name: a host command called `dev` is refused.
- Two `dev` nodes on different ports in one folder share the store, and a `--reset` of one takes it from the other.
