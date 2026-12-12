Verdict: not yet

## Blocking

B1. A client that hangs up before the answer's headers (design.md decisions 5 and 8; spec "A client that goes away"). A request without `stream` gets headers only after the whole billed answer, and hyper drops axum's handler future when the client closes mid-request (`mid_message_detect_eof`). A handler that awaits the upstream itself then counts nothing and frees its place. The agent's shell holds the token: send, hang up, repeat; spend uncounted, cap of 8 gone. Fix: the upstream exchange runs apart from the client and keeps its place until its usage is counted (whole or as a cut). Scenario: a non-streamed request whose client hangs up before the headers is counted, and a 9th request waits meanwhile.

## Notes

1. Size: 208 lines against the rule's ~80; two behaviours (what passes: decisions 1-4; what it costs: 5-7). Over 5 tasks, split at decision 5.
2. axum's default body limit is 2 MB; the "over 32 MiB" test passes under it. Add a passing body above 2 MiB.
3. `cicada-agents` already has axum and hyper directly, so the new tree check must be path-based (`cargo tree -p cicada-agents -i reqwest`).
4. The spec's "never cut a response under way" clashes with SIGTERM's 5 seconds: say "for the budget". Say whether a budget refusal writes `usage.json`.
5. Untested: a failed `usage.json` write, a wrong or missing `anthropic-version`, an unlisted role. An empty token or key should be bad input.

## Questions

Q1. Message keys are allow-listed because a beta may add a field; block keys are not. Allow-list each block type's keys? My pick: yes, same reason, cheap.

## Not checked

No build or test run; the betas' shapes and Claude Code's retries (from recording.md); earlier reviews unread.
