# Docs handoff for sandbox-door-mcp

Version: 0.37.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

`cicada-sandbox door` also serves MCP over streamable HTTP at `/mcp` (ADR 0097, part 7) for the remote MCP servers its
config's new `mcp` lists: the agent asks the door for the run's tools, and the door calls each server with its
credential, which the agent never sees. No node writes `mcp` into a run's `door.json` and no runner points Claude Code
at `/mcp` yet (`sandbox-mcp-run`), so nothing a user runs changes; nothing breaks, as the new fields have defaults and
`door.json` and `usage.json` stay format 1.

Public items, all in `cicada_sandbox::door`: `DoorFile.mcp: Vec<McpServer>` and `DoorFile::mcp(server)`; `McpServer`
(`name`, `url`, `credential_file: Option<PathBuf>`, `tools`; `new(name, url)`, `credential_file`, `tool`, `check`,
`credential_path`), built without the feature `door`; `DoorUsage.mcp: Option<BTreeMap<String, McpToolUsage>>` with
`McpToolUsage` (`calls`, `errors`); `MCP_PLACES` (8). `Door::mcp_waiting` and `Door::with_mcp_times` are
`#[doc(hidden)]`, for tests only. The
`404` message of another path now names `/mcp` too.

Proven by `crates/cicada-sandbox/tests/mcp.rs` (17 tests, the door in-process on loopback before fake MCP servers
that record what they get; the 30-second list limit and the 120-second call limit shortened through
`Door::with_mcp_times` and waited for in real time, as a paused clock also jumps to the time-outs of the connections a
test opens), the unit tests of
`src/door/mcp.rs` (each bad entry fails `DoorFile::parse`; a file without `mcp` parses and writes as before), the doc
example of `McpServer`, and in `tests/door.rs` the new cases of `a_bad_config_exits_2_before_it_listens` and
`an_mcp_servers_url_path_reaches_neither_the_agent_nor_the_log`. No guarantee
row changes.

## 1. The door's MCP endpoint in the architecture

**Where.** `docs/architecture.md`, the `cicada-sandbox` row, with the door's sentences that the `sandbox-door`,
`sandbox-door-budget`, `sandbox-door-llm` and `sandbox-door-egress` handoffs give.
**Text.** Add after the door's proxy: the door also serves MCP over streamable HTTP at `/mcp` for the remote MCP servers
its config's `mcp` lists (`McpServer`: a name of 1 to 32 lowercase letters, digits and `-`, the URL of its endpoint by
the upstream's rule, an optional credential file, and the tools the run may call). It takes the run token as
`Authorization: Bearer` only, answers JSON only and keeps no session of its own. `tools/list` holds only the run's
tools, named `<server>__<tool>` with the server's own definition; the servers whose list it does not hold yet are asked
all at once within 30 seconds and each list it got is kept for the run, a failing server left out and asked again at the
next list. A `tools/call` goes to its server under the server's own name, with the credential as `Authorization: Bearer`
(none without a credential file), and the server's result or error comes back as it came. It keeps one MCP session per
server, opened again once when the server answers `404` to it; at most 8 calls run at once; an unreachable server, a
redirect (never followed), an answer over 4 MiB or a call over 120 seconds is a tool error naming the cause, which never
holds the server's URL, as some providers put a key in its path; a call still under way when the stop's 5-second grace
ends is counted as an error. It refuses a tool outside the run's list (`mcpTool`) and a missing or wrong token
(`mcpToken`), and counts each tool's calls and errors in `usage.json`'s `mcp`.
**Caveats.** Nothing writes `mcp` into a run's `door.json` until `sandbox-mcp-run`. The LLM half still refuses
`mcp_servers` in a message request: Claude Code reaches `/mcp` directly.

## 2. The crate in the map

**Where.** `AGENTS.md`, `Map`, the row of `crates/cicada-sandbox`.
**Text.** The module `door` holds also `mcp` (`McpServer` and its rule, always built) and, behind the feature `door`,
`tools` (the MCP endpoint, its sessions with the remote servers and their tools); `tests/mcp.rs`, the endpoint before
fake MCP servers.
**Caveats.** None.

## 3. The agents guide

**Where.** `docs/guide/agents.md`, the section on the door.
**Text.** None yet: the guide's text on MCP servers waits for `sandbox-mcp-run`, when the catalog's servers reach the
door and Claude Code is pointed at `/mcp`. The facts for it then: the agent sees each tool as `<server>__<tool>`
(Claude Code shows it as `mcp__<its name for the door>__<server>__<tool>`); a tool the server does not offer, or a
server that does not list its tools within 30 seconds, is missing from the list without an error, and the door's log
says why; a call the door could not complete comes back as a tool error whose text begins `the door could not call`,
while a server's own error comes back as the server sent it; `usage.json`'s `mcp` counts calls and the door's own
errors per `<server>/<tool>`, and the refusals `mcpTool` and `mcpToken` are in `refusals`.
**Caveats.** The credential is a bearer token read from a file; no OAuth flow. The door follows no redirect, so a
server whose URL redirects fails every call: give its final URL.

## Blocking

None.

## Status

Built on `main` at `1230f812`, with the design addendum `cd32c57d` (an optional credential file; an unreachable server
as a tool error). Checks: `cargo fmt --all --check`, `cargo clippy -p cicada-sandbox --all-targets --all-features -- -D
warnings`, `cargo test -p cicada-sandbox --all-features`, `cargo check -p cicada-sandbox --no-default-features`,
`bash scripts/ci/feature-builds.sh` and `openspec validate sandbox-door-mcp --strict`; results in the builder's report.
All text above is proposed; no protected prose is written.
