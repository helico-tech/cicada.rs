# Tasks

Normal lane. Version: the batch's unreleased version (`python3 scripts/status.py`'s `release:` line names it; add to its
section). Follow `design.md`; the spec is `specs/sandbox-door`. Builds on `sandbox-door` (archived), whose module
`crates/cicada-sandbox/src/door/` this change extends.

- [x] 1. **The budget and the cost.** Decisions 1 and 3: `DoorFile.budget`, required and above 0; prices read as exact
  decimals of at most 6 places in micro-dollars per million tokens, each counter's cost rounded up to whole
  nano-dollars, the budget in nano-dollars; sums that saturate; `DoorUsage` (`format: 1`, always built) with
  `requests`, `refusals` per rule, the usage and `costNanoUsd` per model, the total and `budgetExceeded`. Verify: "A
  bad budget", a cost at $0.0375 per million tokens rounded up, a sum that saturates.
- [x] 2. **The door's exchange and its places.** Decisions 2 and 5: 8 places, token counting included; a request takes
  its place before its upstream exchange starts in a task of its own, which keeps the place until the answer is
  counted, whatever the client does. Verify: "A client that goes away", "A client that hangs up before the headers",
  "A client that hangs up while it waits".
- [x] 3. **Usage and failures.** Decisions 3 and 4: a stream's and a JSON body's counters, `iterations` summed, both
  cache-write prices; the free failures; a cut at `max_tokens` (at most `contextTokens`) and its last input, or
  `contextTokens` in the 1-hour cache-write counter; `max_tokens` missing or not a positive integer refused before a
  place. Verify: "A streamed response", "A cut stream", "A connection reset after the request went out", "Failures
  that cost nothing", "No max_tokens".
- [x] 4. **The budget, the usage file and the stop.** Decisions 5 and 6: the check when a message request takes its
  place, `budgetExceeded` after a refusal, token counting never refused; one writer of `/out/usage.json` (empty before
  `GET /ready`, after each counted answer and refusal, retried after a failed write, exit 1 when the final write
  fails); SIGTERM answering 503 to requests that wait or come, cuts after 5 seconds. The log line gains the tokens, and
  its method and path are cut as the model is (the proposal's "Findings to take"). Verify: "The budget is spent",
  "Token counting after the budget", "A request that waited for a place", "A response under way at the budget", "An
  output folder that cannot be written", "A later write that fails", "A request that waits at SIGTERM", "SIGTERM",
  "SIGTERM with an answer that does not end", "A final write that fails".
- [x] 5. **Changelog, handoff and finishing checks.** An `Added` entry. `docs-handoff.md` as the Breakage section says.
  `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo clippy -p cicada-sandbox
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada-sandbox --all-features`; `cargo test -p
  cicada-agents`; `bash scripts/ci/feature-builds.sh`; `cargo test -p cicada-examples --test docs`; `openspec validate
  sandbox-door-budget --strict`. The image changes: the batch gate's E2E class is `AgentRunDockerTest`. Commit.
