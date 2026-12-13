Verdict: pass

Reviewer: claude-opus-5-5 (same family, owner: no GPT, 2026-11-28).

## Blocking findings

None. All five tasks are ticked and their work is in the diff. Each of the six scenarios has a test. Versions are 0.37.0 everywhere. The changelog and contract snapshots are updated, and no protected docs were touched. The handoff matches the code.

The change loop's questions:
- `initialize` asking `2025-11-25` gets `2025-06-18` (`initialized()` in `door/tools.rs`).
- The `COPY --chmod` fix touched only `e2e/images/fake-claude/Dockerfile` (the fake's file now goes into the existing `/usr/local/lib`). `images/agent/Dockerfile` is unchanged.

I checked this live, then removed the containers and network: the local `cicada-rs-e2e-agent:door` image, with an `mcp` server, against Claude Code 2.1.346 from the `claude-code` image, using the runner's config. The door logged `POST /mcp 400`, then `initialize 200`, `notifications/initialized 202`, `GET 405` and `tools/list 200`. The init event showed `door` `connected`. The version check does not block Claude Code's later requests.

## Notes

1. `recording.md`, Seen 1 and Against 2, says the door answers `server/discover` with `-32601`. The real door answers that first request `400`, from its `MCP-Protocol-Version` check, before it reads the body. Claude Code still falls back and connects. Correct the text, and record again against the real door image after a Claude Code bump. The binary has a "no pre-2026-07-28 version to fall back to" path.
2. `door_files` adds up bytes, but each file takes at least one 4 KiB page on the tmpfs. So about 250 servers with secrets, or a `door.json` near 1 MiB, pass the `secret` step and then fail at the door's create, after the pools.
3. A secret that is only whitespace becomes an empty file. The door refuses that at start, so the run fails `door` instead of `notStarted`. The LLM key behaves the same today.
4. Rewrapping left short lines in doc comments: in the `runner.rs` module doc ("…and their") and in the `AgentRun` doc ("on the", "goes with").
5. The handoff's Status still names `c2aee04a`.

## Not checked

- Did not run the test suite, the E2E or the gate. Did not check gate evidence for head.
- Did not see which `MCP-Protocol-Version` value the probe carries.
- Did not check which commit built the local images. The door's code is unchanged by this change.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
