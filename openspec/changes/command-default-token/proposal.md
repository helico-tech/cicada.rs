# Proposal

## Why

Factory moves `factory run` onto `App::command` (J2). The command resolves its server and token as the operator
commands do, and only when none of them gives a token and the server is on loopback, it uses the token file of the
local node. `CommandContext` has `default_server` but nothing for a token, and the client it gives cannot take a token
afterwards: the target, its resolution and the flags are private. Factory found the gap on 0.32.0; the owner approved
it on 2026-12-08 (L1, with the shape L2 A).

## What Changes

- `CommandContext::default_token(self, token)`: the token when no flag, variable or context gives one, by the same
  rule as `default_server`. `Debug` shows it as `***`.

## To decide

- Whether a context that gives a server but no token takes the default token (Factory checks the resolved server
  before it passes one).
- Whether an empty or blank default token is refused, ignored or sent.

## Out of scope

- Reading a token file in Cicada (`App::local_token`, declined in J2).
- A closure that finds the token for the resolved server (L2 B, not taken).

## Order

After `pool-ensure`. Before `command-exit-code`.

## Impact

Crates: cicada-app.

Additive public API of `cicada-app`, for 0.32.1. The app guide through the handoff.
