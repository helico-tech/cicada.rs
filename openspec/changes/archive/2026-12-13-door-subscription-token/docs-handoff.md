# Docs handoff for door-subscription-token

Version: 0.39.0, unreleased (opened by `sandbox-door-command`). Refresh the dependency pins of
`docs/how-to/install.md` once it is published.

## What changed

- The catalog's LLM section takes an optional `keyKind`: `apiKey` (the default) or `oauthToken`
  (`cicada_agents::KeyKind`); another value fails the catalog, serde's message naming both. `keySecret` names the
  secret either way. `LlmConfig::key_kind` and `ResolvedLlm::key_kind` carry it; both write it only when it is
  `oauthToken`, and a run saved before 0.39.0 reads as `apiKey`.
- With `oauthToken` the door sends the secret upstream as `Authorization: Bearer <secret>` and no `x-api-key`, and adds
  the beta `oauth-2025-04-20` to the request's betas, once, also when the request named it; the catalog's `betas` need
  not list it, and a request may name it. With an API key that beta is refused unless `betas` lists it. The agent still
  sends only the run token, as `x-api-key` or `Authorization: Bearer`, and the door answers 401 to another; its checks,
  places, budget and counts are unchanged. The secret never enters the agent's container (the runner already removes
  `CLAUDE_CODE_OAUTH_TOKEN` and `ANTHROPIC_AUTH_TOKEN`).
- `cicada-sandbox`: `door::KeyKind`, `door::OAUTH_BETA`, `DoorFile::key_kind` (an `Option` field, and a setter that
  writes it only for `oauthToken`) and `DoorFile::kind_of_key`. A door file that names `keyKind` without the LLM part
  is refused at start, naming `keyKind`; a `command` run's door file never has it, and reads no secret.
- Contracts: `ResolvedLlm` gains `keyKind`, so the agent container's and door's contracts change, under
  `sandbox-door-command`'s raise (`AGENTS_VERSION` 5, no second raise); the snapshots were recorded again. The
  `AGENTS_VERSION` rustdoc names it.
- Not yet checked against the API: no token was given for the change's recording (`recording.md`).

Tests: `a_subscriptions_token_is_swapped_in_with_its_beta`,
`a_subscriptions_door_takes_only_the_run_token_and_a_keys_door_not_its_beta` and the `keyKind` cases of
`a_bad_config_exits_2_before_it_listens` (`crates/cicada-sandbox/tests/door.rs`); `the_kind_of_key_reaches_the_run`
and `another_kind_of_key_fails_the_catalog_naming_the_kinds` (`crates/cicada-agents/tests/llm.rs`);
`the_door_gets_the_kind_of_key` (`crates/cicada-agents/tests/run.rs`).

## 1. The LLM section's `keyKind`

**Where.** `docs/guide/agents.md`, `The LLM section`, the field list: change the `keySecret` bullet and add one after
it.
**Text.** "`keySecret`: the name of the secret that holds the real key, or a subscription's token (`keyKind`), in the
host's secret store: …" (rest as now). New bullet: "`keyKind`: what that secret holds, from 0.39.0: `apiKey` (the
default), an API key or a gateway's key, which the door sends as `x-api-key`; or `oauthToken`, a Claude subscription's
OAuth token such as `claude setup-token` gives, which the door sends as `Authorization: Bearer` with the beta
`oauth-2025-04-20` (ADR 0107). Opt-in, for a developer's own runs on their own machine: a subscription is for its
holder's own use, and Cicada does not tell that use from another's, so do not set it on a node that runs other
people's specs. The budget still counts at the section's prices: on a subscription it is a cap on use, not a bill. A
token that expires or is revoked fails the run's requests as a bad key does (401 from the upstream). This kind is
checked by tests before a fake upstream, not yet by a run against the API."
**Caveats.** An `oauthToken` run needs this release's door image (see 4). The secret is never in the agent's
container, as for a key.

## 2. What passes to the LLM

**Where.** `docs/guide/agents.md`, `What passes to the LLM`, the bullet that starts "The token comes as `x-api-key`".
**Text.** Replace "The upstream gets the real key as `x-api-key`, never the token." with "The upstream gets the real
key as `x-api-key`, or with `keyKind` `oauthToken` the subscription's token as `Authorization: Bearer` and no
`x-api-key`; never the run token." In the headers bullet, after "each of them in the config's `betas` (else `403`)",
add: "; with `oauthToken` the door adds `oauth-2025-04-20` once, and lets a request name it though `betas` does not
list it".
**Caveats.** None.

## 3. Architecture

**Where.** `docs/architecture.md`, the `cicada-sandbox` row of the crates table, "It swaps in the key".
**Text.** "It swaps in the key: as `x-api-key`, or, when `door.json`'s `keyKind` is `oauthToken`, a subscription's
token as `Authorization: Bearer` with the beta `oauth-2025-04-20` (ADR 0107)."
**Caveats.** None.

## 4. Upgrade note

**Where.** `docs/how-to/upgrading.md`, the heading for 0.39.0 that `sandbox-door-command`'s handoff asks for.
**Text.** "The agent contract snapshots' raise also covers the LLM section's `keyKind` in `ResolvedLlm`: record them
once. Before you set `keyKind = "oauthToken"`, move `llm.image` to this release's door image: an older door refuses a
`door.json` with `keyKind`, so the run ends `failed` with the reason `door` only after the runner's 5-minute wait for
the door. A section without `keyKind` writes none and runs on an older door image as before."
**Caveats.** `LlmConfig`, `ResolvedLlm` and `DoorFile` are `#[non_exhaustive]`: the new field breaks no host code.

## Blocking

None.

## Status

All proposed text; no protected file edited. ADR 0107 is set accepted in this change, and its row in
`docs/adr/README.md` was written with the ADR. Task 3, the check against the API, was skipped: no token was given
(`recording.md`). Checks, all passing: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D
warnings`; `cargo clippy -p cicada-agents -p cicada-sandbox --all-targets --all-features -- -D warnings`; `cargo test -p
cicada-agents --all-features` (251 passed); `cargo test -p cicada-sandbox --all-features` (256 passed);
`RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents -p cicada-sandbox --no-deps`; `cargo test -p cicada-examples
--test docs` (11 passed); `cargo test -p cicada-examples --doc` (103 passed); `openspec validate
door-subscription-token --strict`. No E2E, as the tasks ask none.
