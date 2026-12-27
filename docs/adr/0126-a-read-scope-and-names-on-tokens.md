# 0126. A read scope, and names on tokens

Date: 2026-12-26

## Status

Accepted (2026-12-26, task M04). Amends [ADR 0087](0087-scoped-bearer-tokens-for-serve.md): its two scopes, its lines
and its rule for `HEAD`. Amends [ADR 0125](0125-one-openapi-document-per-node.md): a route may name two scopes, and
`GET /openapi.json` no longer needs `operator`. Amends [ADR 0122](0122-routes-for-flow-runs.md): a `read` token reads a
run too. No guarantee, stored format or schema changes. Amended by
[ADR 0146](0146-a-worker-token-limited-to-actor-types.md) (2026-12-27): a `worker` line may limit its token to actor
types, and a token in a variable of the stock server has no space.

## Context

Only `operator` reached the listings, so who may look at a dashboard could also delete. A program that sends a message
and waits for its outcome needed `operator` for the same reason. Nothing told two tokens apart: nobody could see who
paused or purged something. And the stock server took one token per scope, so a token could not be replaced without a
break.

## Decision

- **Three scopes.** `read` reaches every `GET` that the OpenAPI document of the node describes, `worker` what it did,
  and `operator` every route. `read` and `worker` do not include each other; a token may have both. The registered
  types, a flow run and `GET /openapi.json` take either.
- **A route without a description needs `operator`**, also a `GET`. The check cannot know what a host's plain `Router`
  gives away.
- **`HEAD` needs what `GET` needs.**
- **The document names the lowest scopes**, each as a requirement of its own, so one of them is enough:
  `[{"bearer": ["read"]}, {"bearer": ["worker"]}]`. `operator` is always enough and is not repeated. An operation that
  a known token can be refused on has a `403`.
- **A line of tokens is `<scopes> sha256:<hex> [name]`**, the scopes with commas. The name is 1 to 64 letters, digits,
  `.`, `_`, `-` and `@`, so it can go into a log line as it is; `unknown`, `unnamed`, `none` and `host`, which the log
  uses itself, are refused in any case of the letters. Two lines may have one name, which is how a token is replaced;
  one hash twice stays an error. A line without a name is as before.
- **One log line for each write that needs `operator`**, when it ends, at `info` with the target `cicada::audit`: the
  token's name, the method, the path and the status. One that the token check refuses has a line too; one that the check
  for web pages (ADR 0112) or a layer of the host refuses before it has none. One that ended without an answer, as its
  client went away, the node stopped or the handler panicked, has the status `unanswered`: it may have taken effect. The
  line never holds the body, the query or the token. Without a name it says `unnamed`, for an unknown or missing token
  `unknown`, on a node without auth `none`, and with a login of the host's own `host`. The path is the one the client
  asked for, with the prefix of a host that nests the API. All but printable ASCII in it is percent-encoded, so that
  nobody writes a field or a line of their own, and after 1 KiB it ends with `<cut>`. What a `worker` token may do has
  no line: there are many, and the turn log shows them.
- **The stock server** has `CICADA_READ_TOKEN`, and each of its three variables takes one or more entries with commas,
  `token` or `name:token`. A token in the variables for reading and for a worker gets both scopes.

## Consequences

- **A `read` token sees everything**: the state of every actor and the payload of every message, with the secrets in
  them. It is not a token for guests.
- A route that a crate adds must be described with a scope. A test in `crates/cicada` asks every described route with
  each scope, so a new `GET` that `read` does not reach, or a new write that a worker reaches, fails there.
- **A token of the stock server with a comma or a colon must be replaced.** The start fails where it can tell: a part
  that is too short, a second colon, a name with other characters. It cannot tell every one.
- `RouteScopes::needed` returns the scopes that are enough, in place of one.
- The log line is a line of the log and no audit record: a call in Rust on `ActorSystem` has none, a bulk call shows its
  path and not what it touched, and a process that is killed writes none for the requests it was in.

## Not chosen

- `worker` that may read messages: a leaked worker token would then list everything.
- Accounts, expiry, tokens per type and a stored audit table: a name, commas and a restart cover the need.
- A new form for the stock server that also takes tokens with commas: hex and base64 have neither character.
