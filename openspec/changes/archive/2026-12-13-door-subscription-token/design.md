# Design

The door sends the real key as `x-api-key` (`crates/cicada-sandbox/src/door/server.rs`), and ADR 0097 left
subscription tokens out. Factory runs on a developer's Claude subscription (its gap 2; the owner's yes, F2, on
2026-12-13). Claude Code, given `CLAUDE_CODE_OAUTH_TOKEN`, sends `Authorization: Bearer` and the beta
`oauth-2025-04-20`. ADR 0107 (proposed with this change) records the decision. Version: the unreleased 0.39.0.

## Decisions

1. **A kind of secret, not a second secret.** The LLM section gains `keyKind`, `apiKey` (the default) or
   `oauthToken`; `keySecret` names the secret either way. `LlmConfig`, `ResolvedLlm` and `DoorFile` gain it;
   `DoorFile` writes it only when it is `oauthToken`, so an older door image still reads every file of a key. Two
   enums, one in each crate, mapped in `door_files`, as `run-effort` maps its `Effort`: `ResolvedLlm` derives
   `JsonSchema` and `DoorFile` does not (round 1, note 2). A stored `ResolvedLlm` without the field reads as `apiKey`.
   A door file without the LLM part (`sandbox-door-command`) refuses `keyKind`, as it refuses `betas` and
   `serverTools`, and a `command` run's door file has none and reads no secret (note 1). Not taken: a field
   `oauthTokenSecret` beside `keySecret`, two names for one secret and a rule for both being set.

2. **The door's headers.** With `oauthToken`, the door sends `Authorization: Bearer <secret>` instead of `x-api-key`,
   and adds `oauth-2025-04-20` to the betas the request sent, once even when the request named it, so a catalog's
   `betas` need not list it and a run cannot drop it (note 4). The agent still sends the run token as its key, the door
   still answers 401 to another, and the checks, places, budget and counts stay as they are. The header set is Claude
   Code's own with such a token; the recording of decision 5 checks it against the API.

3. **Never in the container.** As for a key: the secret goes into the door's secret files only, and the runner already
   removes `CLAUDE_CODE_OAUTH_TOKEN` and `ANTHROPIC_AUTH_TOKEN` from the agent's environment.

4. **Budget and docs.** The door counts at the API's prices: on a subscription that is a cap on use, not a bill. The
   guide documents `oauthToken` as opt-in, for a developer's own runs on their own machine, not a node that runs
   other people's specs (ADR 0107).

5. **Checked against the API.** When the owner gives a subscription's token (K2, asked with this change: from
   `claude setup-token`, at `~/.config/cicada/claude-oauth.token`, mode 600), the builder makes one Haiku run through
   the door with it, as `sandbox-real-run` did, with the same key rules, and records the outcome in this folder's
   `recording.md`. Without a token the change lands on the tests (Tests, below; note 3), and the guide says the kind is
   not yet checked against the API.

6. **The version.** `ResolvedLlm` and the door's request change, under `sandbox-door-command`'s `AGENTS_VERSION` 5 in
   the same 0.39.0: the snapshots are put back and recorded again, no second raise. ADR 0107 becomes accepted when
   this change lands.

## Tests

`cicada-agents`: a catalog with each kind and with a bad one; the door's file with and without `keyKind`.
`cicada-sandbox`: the door before a fake upstream sees `Authorization: Bearer`, no `x-api-key`, and
`oauth-2025-04-20` among the betas with `oauthToken`; `x-api-key` and no `Authorization` without it; the run token is
still the only key the door takes; a door file without the LLM part with `keyKind` is refused.

## Breakage

**BREAKING** only through the contract snapshots, under 0.39.0's raise; `LlmConfig`, `ResolvedLlm` and `DoorFile` are
`#[non_exhaustive]`, so the new field breaks no host code. Handoff (note 5): the agents guide's LLM section (`keyKind`,
the opt-in wording, the budget on a subscription) and its `keySecret` line, its sentence that the upstream gets the real
key as `x-api-key`, the `cicada-sandbox` row of `docs/architecture.md` ("swaps in the key"), and an upgrade line: an
older door image refuses a file with `keyKind`, so an `oauthToken` run on it ends `door` after the runner's wait for the
door. ADR 0107's row is written with this change.

## Design review

Round 1 (`door-subscription-token.design.1`, not yet): B1 the spec delta modifies the requirement of the key's swap
instead of adding one that contradicts it. Notes taken: `keyKind` refused without the LLM part, two enums, the
reference to the tests, the betas' wording and the handoff's places. No second round: the fix is the spec's text.
