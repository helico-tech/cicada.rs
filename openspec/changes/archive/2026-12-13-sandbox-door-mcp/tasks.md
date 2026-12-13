# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add to its
section). Follow `design.md`; the spec is `specs/sandbox-door` (one modified requirement, one added). Crate:
`cicada-sandbox` only, behind its feature `door`, beside the door's LLM half and proxy (`src/door/`).

- [x] 1. **The config.** Decision 1: `McpServer` and `DoorFile.mcp`, with every start-up check. Verify: "A bad entry"
  and each other bad entry of decision 1 failing `DoorFile::parse`; a file without `mcp` parses and writes as before.
- [x] 2. **The endpoint.** Decision 2: `POST /mcp` with `initialize`, `notifications/initialized`, `ping`, the token,
  `405`, `-32601`, `413`; the path rule for `/mcp`. Verify: "No token", `/mcp` no longer `404` and another path still,
  the modified requirement's scenarios still passing.
- [x] 3. **The tools.** Decision 3: the servers' lists at once under 30 s, kept for the run, a failed one asked again,
  the door's names. Verify: "The run's tools" across two pages, "A server that fails its list".
- [x] 4. **A call and the usage.** Decisions 4 and 5: the session per server and the new one after a `404`, JSON or SSE
  answers, 8 places, the bounds, no redirects, `SIGTERM`, `DoorUsage.mcp`. Verify: "A call", "A tool outside the list",
  "A session the server forgot", "A slow server" in real time with short limits set through the hidden
  `Door::with_mcp_times` and a unit test pinning the defaults, "A redirect or a large answer", the ninth call waiting,
  the usage per tool.
- [x] 5. **Changelog, handoff and finishing checks.** `Added` entries; `docs-handoff.md` with the `cicada-sandbox` row
  of `docs/architecture.md`. `cargo fmt --all --check`; `cargo clippy -p cicada-sandbox --all-targets --all-features
  -- -D warnings`; `cargo test -p cicada-sandbox --all-features`; `cargo check -p cicada-sandbox
  --no-default-features`; `bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-door-mcp --strict`. Commit.
