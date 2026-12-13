Verdict: not yet

## Blocking

B1. The door delta contradicts the live spec. `openspec/specs/sandbox-door/spec.md`, "The door serves the LLM behind the run token with the real key", scenario "The key is swapped": the upstream gets the real key as `x-api-key`, whatever the door's file says. The change ADDs a requirement that says the opposite for `oauthToken`, and its "A key as before" scenario repeats the old one. Once archived, the two requirements disagree. Fix: make it a MODIFIED requirement. Scope "The key is swapped" to a file with no `keyKind`, add the token scenario, and keep "Another token".

## Notes

1. `keyKind` in a door file without the LLM part (`sandbox-door-command`'s `DoorFile`): say the door refuses to start, as it does for `betas` and `serverTools`. Add a door test, and a `command` run's scenario: no `keyKind`, no secret read.
2. Name the type. `ResolvedLlm` derives `JsonSchema` and `DoorFile` has none, so there are two enums mapped in `door_file`, as `run-effort` did. Also say that a saved `ResolvedLlm` without the field reads as `apiKey`.
3. Decision 5 says "the tests of decision 6". The tests are in the Tests section; decision 6 is the version.
4. The spec scenario says "the run's betas". Say "the betas the request sent", and that `oauth-2025-04-20` is sent once even when the agent sent it too.
5. The handoff misses some places. In the agents guide, lines 747–748 ("the upstream gets the real key as `x-api-key`") and the `keySecret` line (about line 165). In `docs/architecture.md`, the `cicada-sandbox` row ("swaps in the key"). The upgrade note needs a line too: an older door image refuses `keyKind` (`deny_unknown_fields`), so an `oauthToken` run fails `door` only after the runner's 5-minute wait.

## Questions for the owner

None. K2, the token, is already asked, and decision 5 covers both answers.

## Not checked

- The beta name and the headers against the real API (no token, as the brief says).
- Whether the API takes an OAuth token on `count_tokens`.
- The worktrees of `sandbox-real-run` and `run-effort`. I read only `sandbox-door-command`'s `DoorFile`.
