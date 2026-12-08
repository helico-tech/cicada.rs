# Design

Make a blank token count as none wherever the command line takes one, and make a blank `CICADA_SERVER` and
`CICADA_CONTEXT` count as unset for every command, as they already do for `worker`. One crate, `cicada-app`. The owner
approved building it on 2026-12-08 (B1) and left the picks to the loop (standing yes on Factory asks). No guarantee,
wire format or schema changes, so no ADR. Version 0.33.1, a patch: no API changes, three inputs that were taken as
given now count as unset.

## Today

- `config::resolve_or` takes `CICADA_SERVER`, `CICADA_CONTEXT` and `CICADA_TOKEN` when they are not empty. A value of
  only spaces is taken: `CICADA_TOKEN="  "` sends `Authorization: Bearer   ` and hides the host's `default_token`.
- `--token` and a context's `token` are taken as given. A token with a space or newline at an end, such as one read
  with `$(cat file)` into `" ab\n"`, fails the request with "invalid token: failed to parse header value".
- `settings::http_target` (the worker over HTTP) removes a blank `CICADA_SERVER` and `CICADA_CONTEXT` before it calls
  `resolve`, so the worker already treats them as unset; the operator commands and host commands do not.
- `CommandContext::default_token` already counts a blank default token as none (0.32.1), but sends a non-blank one
  untrimmed.

## Decisions

1. **A token is trimmed wherever it comes from**: `--token`, `CICADA_TOKEN` and the chosen context's `token`, in
   `resolve_or`, and the host's `default_token`, in `CommandContext::target` (today it is only checked for blank, then
   sent untrimmed, so `default_token(fs::read_to_string(f)?)` fails on a newline; design review round 1). A token that
   is blank after trimming counts as none, so the next source applies: the flag, then the variable, then the context,
   then the host's `default_token` (host commands). A bearer token never holds whitespace (RFC 6750), so trimming
   changes no valid token. This holds for the operator commands, host commands and the worker over HTTP, as all three
   resolve through `resolve_or`. With no token at all, the requests carry no `Authorization` header unless the context's
   headers hold one. Reason: one rule for every source, and the rule 0.32.1 gave the default token.
2. **A blank `--token` counts as none** (D1). `--token "$T"` with `T` unset then falls through to `CICADA_TOKEN`. The
   worker's mode check is unchanged: it looks only at whether a flag was given, so `worker --store --token ""` stays
   refused as a store worker with an HTTP flag. Not taken: refusing it with exit code 2 (a new error path and a special
   case for one source; a blank token is no valid token either way).
3. **A blank `CICADA_SERVER` or `CICADA_CONTEXT` counts as unset** for every command (D2), in `resolve_or`. A non-blank
   value is used as given, as today: a server with a space at an end fails loudly (`ActorClient` joins it with the path
   into an invalid URL), and a context name is looked up exactly. `settings::http_target` then needs no clean-up of its
   own and calls `resolve` with the environment as it is; its rustdoc keeps saying that a blank variable counts as
   unset. Not taken: leaving the operator and host commands as they are (the worker and the other commands would keep
   resolving the same environment differently); trimming non-blank values (no failure needs it).
4. **The flags `--server` and `--context` stay as given.** A blank one fails loudly today (`no context ''`, or an
   invalid URL), unlike a blank token, which silently changes the authorization. `CICADA_CONFIG`, `XDG_CONFIG_HOME` and
   `HOME` stay as they are: they are paths, and an empty one already counts as unset.
5. **A context's blank token is skipped when read** (D3), by decision 1. `config set-context` stores the token of
   `--token` trimmed, and no token when it is blank, so a new file never holds a blank one. Not taken: refusing a blank
   token when writing (an error for a value that is harmless when read); refusing a file that holds one (it breaks every
   command for a value that counts as none).
6. **Secrecy is unchanged.** No message, `Debug` output or error shows a token; the trimming happens before the token
   reaches a header, so the header error for a token with a newline at an end no longer occurs.

## Docs

No doctest, link, guarantee row or skill route breaks. The handoff asks the docs session to say in
`docs/guide/app.md` (where the token and the variables of the operator commands are described) and the upgrade guide
that a token is trimmed and a blank one counts as none, and that a blank `CICADA_SERVER` or `CICADA_CONTEXT` counts as
unset for every command. `docs/reference/cli.md` does not change: no help text changes.

## Risks

- A script that set `CICADA_TOKEN="  "` on purpose to send no token to a server that refuses it, while a context gives
  a token, now sends the context's token. That was not a working way to send no token: it sent `Bearer   `.
