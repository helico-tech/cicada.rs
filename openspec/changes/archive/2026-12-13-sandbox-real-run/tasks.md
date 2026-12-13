# Tasks

Normal lane, no version (`Crates: none`). Follow `design.md`. Never read, print, copy or log
`~/.config/cicada/anthropic.key`; never put a raw system prompt, raw request or raw transcript in the repository.

- [x] 1. **The step.** Decisions 1, 2 and 4: the scratch step from `AgentRunDockerTest`'s door setup with the real
  `claude-code` image, `FolderSecrets` on `~/.config/cicada`, `keySecret` `anthropic.key`, the prices from the live
  pricing page (dated), `PT5M`; its source as `recording-step.rs` in this folder. Verify: it builds; a `command` run
  through it completes (no API call).
- [x] 2. **Runs a and b.** Decision 3: Haiku, then Opus, the stop rule after each. Verify: each end and the door's
  `usage.json`, compared as decision 5 says.
- [x] 3. **Runs c and d.** Decision 3: the spent budget, then WebSearch. Verify: c's end; d's search, `pause_turn` and
  the server tool's blocks, as decision 6 says.
- [x] 4. **The key check.** Decision 2: `grep -rlF -f` exits 1 over every kept path, the SQLite file included.
- [x] 5. **`recording.md` and finishing.** Decision 7: the method, the runs, the numbers, the total, the findings (each
  naming its owner or marked new). `openspec validate sandbox-real-run --strict`; the key check again over
  `recording.md` and `recording-step.rs`. Commit only this folder's files.
