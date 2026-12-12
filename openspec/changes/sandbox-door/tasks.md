# Tasks

Normal lane. Version: the batch's unreleased version (`python3 scripts/status.py`'s `release:` line names it; add to its
section). Follow `design.md`; the spec is `specs/sandbox-door`. The shapes Claude Code sends are in `recording.md`; the
raw recording stays out of the repository.

- [x] 1. **The command, its config, start and stop.** Decisions 1 and 2: `cicada-sandbox door` with `--in`, `--out`
  and `--listen`; `DoorFile` (`format: 1`, unknown fields refused, `prices` with every rate and `contextTokens`)
  always built; the server behind the new default feature `door`; bad input, an empty token or key and a port in use
  exit 2 before listening; `GET /ready`; SIGTERM. `scripts/ci/feature-builds.sh` builds `cicada-sandbox` with no
  features, `cli` alone and `door` alone; `scripts/ci/dependency-trees.sh` checks that `cicada-agents` has no
  `reqwest` and no path to `axum` or `hyper` through `cicada-sandbox` (`cargo tree -i`). Verify: "Ready", "A bad
  config", "SIGTERM", a port in use.
- [x] 2. **The token, the key and the headers.** Decision 3: the token as `x-api-key` or `Bearer` in constant time;
  only the named request headers sent on, the real key set; every `anthropic-beta` line read and one header sent;
  `anthropic-version` `2023-06-01`; no redirect followed. Verify: "The key is swapped", "Another token", an unlisted
  beta on a second line, another `anthropic-version`, a redirect not followed.
- [x] 3. **What passes.** Decision 4: the checks in their order with their statuses; the paths and `?beta=true`; the
  top-level fields, `context_management`'s edits, message keys and roles, tools, the block walk at every depth with
  each type's keys (from the API reference with the listed betas, answer-side keys included), sources and `file_id`,
  server-tool blocks; the checked body encoded again. Verify: "A server tool", "A URL source", "A thread of another
  run", "A tool brought in a message", "A request as Claude Code sends it", "A server tool's result sent back", "A
  file_id in a tool call's input", "A URL nested in a document", "A message with another key", "A compaction edit", "A
  block key outside its type's list", "A schema with a field named source", "A duplicate key", "Another endpoint", a
  body over 32 MiB, one of 3 MiB and one that is not JSON.
- [x] 4. **Passing the answer.** Decision 5: the answer streamed as it comes with the named response headers only; 502
  `api_error` for an upstream not reached or failing before its headers; the connect time-out, TCP keep-alive and the
  log line. Build the image's `sandbox` target once (`docker build --target sandbox -f images/agent/Dockerfile .`).
  Verify: "A streamed response", "A JSON answer", "An upstream that cannot be reached".
- [ ] 5. **Changelog, handoff and finishing checks.** An `Added` entry. `docs-handoff.md` as the Breakage section says.
  `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo clippy -p cicada-sandbox
  --all-targets --all-features -- -D warnings`; `cargo test -p cicada-sandbox --all-features`; `cargo test -p
  cicada-agents`; `bash scripts/ci/feature-builds.sh` and `bash scripts/ci/dependency-trees.sh` (or as the gate runs
  them); `cargo test -p cicada-examples --test docs`; `openspec validate sandbox-door --strict`. The image changes: the
  batch gate's E2E class is `AgentRunDockerTest`. Commit.
