Verdict: not yet

## Blocking

B1. "An upper bound of the bill" (proposal; design 3) fails with server tools. Decision 5 says their `iterations` bill several context windows while `message_start` shows one; a cut counts that input plus `max_tokens`, no server-tool requests, and an iteration on another model is priced at the request's. Fix: claim the bound only with empty `serverTools`, in the handoff and `sandbox-door-llm`'s catalog finding.

B2. Error paths without a scenario (design 1, 6; spec). A missing or negative `budget` exiting 2: no scenario, no test; zero is undecided. SIGTERM's scenario omits counting a response still under way after 5 seconds as a cut. Exit 1 on a failed final write: no test.

## Notes

1. `max_tokens` missing, not a positive integer, or huge: undecided for a cut. My pick: refuse at the door (the API answers 400 anyway), count at most `contextTokens`, saturate the sums (release builds wrap).
2. Places: does `count_tokens` take one, or get the budget refusal? Spawn the exchange only once placed, so a waiter whose client leaves never goes out.
3. `DoorUsage`: which requests are counted; whether 401 and 404 are refusals; the cost's unit.
4. Docs: `usage.json` is container contract; also name the `cicada-sandbox` row of `docs/architecture.md`. For `sandbox-door-llm`: the door's stop grace above 5 seconds plus the write.
5. Size: if tasks pass 5, split the places and budget off.

## Questions

Q1. A reset before `message_start` counts a context window at the 1-hour rate; a small budget can end `budgetExceeded` on transport errors alone. Accept, and name it in the handoff? My pick: yes.

## Not checked

No build or test. API billing of cut answers and `iterations`, and Claude Code's 403 handling, taken from the design. Round 8 of `sandbox-door` read only for B1's context.
