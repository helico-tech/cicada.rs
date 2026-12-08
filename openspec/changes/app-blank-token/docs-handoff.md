# Docs handoff for app-blank-token

Version: 0.33.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- `cicada-app`, every command that reaches a server (the operator commands, host commands through `CommandContext`, and
  `worker` over HTTP): a token from `--token`, `CICADA_TOKEN`, the chosen context's `token` or the host's
  `CommandContext::default_token` is trimmed. One that is blank after trimming counts as none, so the next source
  applies: the flag, then the variable, then the context, then the host's `default_token` (host commands only). With
  no token at all the requests carry no `Authorization`, unless the context's headers hold one.
- Before: `CICADA_TOKEN="  "` sent `Authorization: Bearer   ` and hid the context's token and the host's default token;
  a token with a space or newline at an end (`" ab\n"`, from `$(cat file)`, or `default_token(fs::read_to_string(f)?)`)
  failed with "invalid token: failed to parse header value". A bearer token never holds whitespace (RFC 6750), so no
  valid token changes.
- `--token ""` counts as none too, so `--token "$T"` with `T` unset falls through to `CICADA_TOKEN`. `worker --store
  --token ""` is still refused, as before.
- A blank `CICADA_SERVER` or `CICADA_CONTEXT` counts as unset for the operator and host commands too (the worker
  already did this). A non-blank one is used as given, and so are the flags `--server` and `--context`, a blank one
  included (it still fails loudly: `no context ' '` or an invalid URL).
- `config set-context --token` stores the token trimmed, and no token when it is blank.
- No help text changes, so `docs/reference/cli.md` stays. No API, wire format, schema or guarantee changes.

Proof: `a_token_is_trimmed_and_a_blank_one_counts_as_none`,
`a_blank_server_or_context_variable_counts_as_unset_but_a_flag_is_used_as_given` and
`the_host_s_default_token_comes_after_the_flag_the_variable_and_the_context` in `crates/cicada-app/src/config.rs`;
`a_blank_token_is_stored_as_none_and_a_blank_variable_gives_way_to_the_context` in `crates/cicada-app/tests/cli.rs`.

## 1. Blank values in the table of server and credentials

**Where.** `docs/guide/app.md`, `Server and credentials`, after the table (before the paragraph on
`CommandContext::default_server`).

**Text.** "From 0.33.1 every token is trimmed, and a blank one (empty or only whitespace) counts as none, so the next
source applies; `config set-context` stores no blank token. A blank `CICADA_SERVER` or `CICADA_CONTEXT` counts as
unset for every command; the flags `--server` and `--context` are used as given."

**Caveats.** The context's headers are not trimmed or skipped (out of scope).

## 2. The default token of a host command

**Where.** `docs/guide/app.md`, `Commands of the host`, the bullet **Default token.** ("A blank token counts as none").

**Text.** Add: "From 0.33.1 it is trimmed, as every other token, so `ctx.default_token(std::fs::read_to_string(f)?)`
works without a `trim()`; a context whose token is blank takes the default token." The example near "A missing or
empty token file gives a blank token" may keep its `token.trim()`; it is now optional.

## 3. Upgrade note

**Where.** `docs/how-to/upgrading.md`, a new `Upgrade to 0.33.1` section above `Upgrade to 0.33.0`.

**Text.** "Version 0.33.1 breaks no API. Every token of the command line (`--token`, `CICADA_TOKEN`, a context's token,
a host's `default_token`) is trimmed, and a blank one counts as none; a blank `CICADA_SERVER` or `CICADA_CONTEXT`
counts as unset for every command. A script that set `CICADA_TOKEN="  "` while a context or the host gives a token now
sends that token; before, it sent `Bearer   `, which no server accepts."

## Blocking

None.

## Status

Ran `cargo test -p cicada-examples --test docs` (11 passed) and `--test skill` (18 passed), and `cargo test -p
cicada-app --all-features` with PostgreSQL (all passed, the check of `docs/reference/cli.md` included). The texts above
are proposed; no prose is written.
