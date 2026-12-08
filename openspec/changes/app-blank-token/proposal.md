# Proposal

## Why

0.32.1 made a blank `default_token` and a blank `RUST_LOG` count as unset (owner: L2 A, L3 yes, 2026-12-08). The
token of the command line does not follow that rule yet. Factory's review of `factory run` on 0.32.1 (2026-12-08)
found that `CICADA_TOKEN="  "` sends `Authorization: Bearer   `, so it also hides the host's `default_token`. It also
found that `CICADA_TOKEN=" ab\n"` (a token read with `$(cat file)`) fails with "invalid token: failed to parse header
value". An empty `CICADA_TOKEN` already counts as unset (`from_env` in `crates/cicada-app/src/config.rs`); a
whitespace-only one does not, and `--token` and a context's token are taken as given. Factory accepts the current
behaviour and needs nothing; this is for consistency.

## What Changes

- A token from `--token`, `CICADA_TOKEN` or a context is trimmed. A blank one counts as none, so the next source
  applies: the variable, then the context, then the host's `default_token`. A bearer token never holds whitespace
  (RFC 6750), so trimming changes no valid token.

## To decide

- Whether a blank `--token` counts as none, or is refused (exit code 2) as a mistake.
- Whether `CICADA_SERVER` and `CICADA_CONTEXT` take the same rule (blank counts as unset), for one rule for every
  variable.
- Whether a context file's blank token is refused when written (`config set-context`) or only skipped when read.

## Out of scope

- The headers of a context.

## Order

After `give-back-check`. Before nothing.

## Impact

Crates: cicada-app.
