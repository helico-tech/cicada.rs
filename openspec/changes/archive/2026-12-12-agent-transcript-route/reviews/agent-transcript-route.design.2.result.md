Verdict: ready for tasks

## Blocking

None.

## Notes

1. **Keys** (decision 3, spec). "A key the run type refuses is 404" has no scenario; add one (`.`). An undecodable key (`%FF`) is not named: axum's `Path<String>` answers its own `400` text. Map it to 404, or name the 400. Say the 404 and 400 bodies (problem+json, or empty).
2. **Interval** (decision 4). "The interval that `archiver` was given, whichever was called first" reads two ways. Say the router copies the interval when built, and its rustdoc says to call `archiver` first.
3. **Factory sentence** (decision 2). "Or calls `transcript` from a route of its own" is just as open on loopback; by the design's own rule that route needs the same auth. Keep it out of the guide, and do not reuse `App::http_with`'s loopback-only example there. The handoff should say event text comes from the agent (tool answers, web pages): show it as text.
4. **Leaving.** A page that ignores `end` reconnects about every 3 s, each time reading the whole `/out/transcript.jsonl`; say so in the handoff. Add a scenario that a closed response drops the reader and frees its follow place, as `GET /changes` tests; the 32 places depend on it.
5. **Docs and proposal.** The handoff misses the `cicada-agents` rows of `docs/architecture.md` and the AGENTS.md map (parts and dependencies). The Why's "should look like `projection-api`'s" is stale: the wire follows `GET /changes`.

## Questions for the owner

None.

## Not checked

Nothing is built, so no build or tests. The agent-transcripts reader was read in its build worktree (291ed759) for signatures only. EventSource behaviour is from the HTML spec, not a browser. axum 0.8.9's `Event::data` splits `\r` and `\n` into `data:` lines, so a raw line cannot inject fields. `openspec validate --strict` passed.
