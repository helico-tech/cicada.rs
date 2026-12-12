Verdict: not yet

## Blocking

B1. A stop has no path (design 7). On a timeout or stop the container actor sends SIGTERM, waits 10 s, then copies `/out` (ADR 0066). No outcome or scenario; the session stays in `/tmp` and `end.json` is never written, so `timedOut` loses the session and usage of ADR 0097 part 4. As PID 1 the runner ignores SIGTERM. Do: on SIGTERM end the program, keep the session, write `end.json` `stopped`; require `init`.

B2. Leftovers race the result check (design 6-7). A detached agent shell outlives Claude Code and can rewrite `result.json` or `end.json` after the check. Do: kill remaining processes first; state that `end.json` is in the agent's reach, so `agent-run` checks the result again.

B3. How `run.json` grows is open (design 1); `sandbox-changes`, `agent-inputs` and the door add fields. Do: refuse unknown fields, keep `format` 1 for added optional ones, node omits unset ones.

B4. A schema that does not compile has no outcome (design 6). Do: compile before the program starts, `badInput`, scenario.

## Notes

1. Checkout `CLAUDE.md`: decided at build time, no scenario. The Agent SDK loads project `CLAUDE.md` only with `project`: expect appending; say whether `@imports` follow. Prefer `--permission-mode bypassPermissions` to `defaultMode`.
2. `/work`, `/out`, `/tmp` writable by the non-root user: who makes them, outcome when missing.
3. `COPY --from=…` is open; add a `.dockerignore`. Moving the stage to `agent-run`, its first tester, trims this change (at 5 tasks).
4. Outcome order: non-zero exit with a valid result; exit 0 with `error_max_turns`; runner I/O failure or panic.
5. `claudeCode` vs `claude-code`: one spelling.

## Questions

Q1. Do a checkout's skills, agents and `@imports` count?
Q2. Stage published per release, or built by each consumer?

## Not checked

No Claude Code run, no build. `openspec validate --strict` passed.
