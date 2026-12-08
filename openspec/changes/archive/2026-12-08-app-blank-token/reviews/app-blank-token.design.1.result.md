Verdict: not yet

## Blocking

1. **The default token is left out of the trim rule.** design.md, Decision 1, says "one rule for every source", but lists only `--token`, `CICADA_TOKEN` and the context's token. `CommandContext::target` (config.rs) tests the default token with `trim()` but sends it untrimmed. So a host that calls `default_token(fs::read_to_string(f)?)` still gets "invalid token" for a trailing newline: the same failure this change fixes. Settle it. My pick: trim it too (one line, and a scenario `default_token(" local\n")` → `Bearer local`). Otherwise, list it under "Not taken" with a reason.

## Notes

1. Spec deltas: the ADDED requirements sit beside the cli requirements "finds its server" and "sends the configured credentials" ("SHALL be `--token`, else …"), which then read differently for a blank value. Write them as MODIFIED. The host-command scenario belongs with the app spec's "A host command reaches the server as the operator commands do".
2. The reason in Decision 3 is wrong for a trailing space. `ActorClient` builds `format!("{base}{path}")`, so `CICADA_SERVER="http://x "` becomes `http://x /…`, which fails as "Invalid API URL". The URL parser strips spaces only at the ends of the whole string (checked with Node's WHATWG `URL`). The failure is loud, so "as given" can stay; just fix the reason.
3. Decision 2 overclaims: `worker --store --token ""` stays refused, because `worker_mode` checks `args.token.is_some()`. Say so in the design. My pick: keep it refused.
4. The proposal is stale: What Changes covers only the token, and "To decide" is still open. Make it match the design.
5. Add a scenario for a blank token with no other source: no `Authorization` header. That is the Factory case itself.

## Questions for the owner

None.

## Not checked

No build or tests were run. The url crate was not checked itself, only Node's WHATWG parser. Not read: the TUI, CHANGELOG, the version rules.
