# Docs handoff for sandbox-mcp-catalog

Version: 0.37.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

The catalog names MCP servers, such as GitHub's, and the tools of each that a run may use, each tool with the trifecta
marks the host gives it. A Claude Code spec asks for tools by `<server>/<tool>`; the catalog refuses one it does not
list, and the trifecta rule counts each tool's marks. The resolved run holds the servers and their tools for the node
to give the door. No existing catalog or spec behaves differently: a spec that asks no tool gets none, as before.

This change is the catalog only. The door's MCP endpoint (`sandbox-door-mcp`) and the run's wiring (`sandbox-mcp-run`)
come next: until they land, a spec that asks for tools is accepted and its agent gets no tool. Write the guide's text
on tools once `sandbox-mcp-run` has landed, or say this plainly if the guide is written before.

Public items, all in `cicada-agents`:

- `CatalogConfig.mcp: BTreeMap<String, McpServerConfig>` (TOML `[mcp.<server>]`, left out of the JSON when empty).
  A server's name is 1 to 32 lowercase letters, digits and `-`; not `app`, kept for the app's own tools; no `_`, so
  the first `__` of the door's `<server>__<tool>` ends the server.
- `McpServerConfig` (`url`, `secret: Option<String>`, `tools: BTreeMap<String, McpToolConfig>`) with `new(url)`.
  `url` is kept as written, a trailing `/` included, and checked by the door's `upstream_base` (`https`, or `http` to a
  loopback address; no user, query or fragment). `secret` names the secret in the host's `SecretStore` whose value the
  door will send as `Authorization: Bearer`; none for a server without a credential. `tools`: at least one, keyed by
  the name the server lists, 1 to 64 letters, digits, `_` and `-`, and no longer than Claude Code's
  `mcp__door__<server>__<tool>` allows within the API's 64 characters.
- `McpToolConfig` (`marks: BTreeSet<Mark>`, required) with `new(marks)`. No mark is forced; `[]` is allowed.
- `RunSpec.tools: Vec<String>` (JSON `tools`, left out when empty), each `<server>/<tool>`.
- `Resolved.tools: Vec<ResolvedServer>` (left out when empty; a run saved before has none), one per server in the
  catalog's order; `ResolvedServer` (`name`, `url`, `secret`, `tools`) with `new(name, url, tools)`.
  `Resolved::new` sets none.
- New rules: `tool.name` and `tool.harness` (the spec's own check, after `egress.harness`, before `changes.checkout`),
  `tool.unknown` (the catalog's, after `egress.unknown`, before the limits), `tool.invalid` (the run's own, after
  `egress.invalid`, for either harness). The list on `Refusal` has them in their places.
- `Catalog::new` fails with the entry `mcp.<server>` (name, URL, secret, no tool) or `mcp.<server>.tools.<tool>` (the
  tool's name and its length); a tool without `marks` fails to parse.

Proven by `crates/cicada-agents/tests/mcp.rs` (`a_server_and_its_marked_tools_read_from_toml`,
`a_bad_server_fails_to_load`, `a_listed_tool_resolves_under_its_server`, `the_specs_json_with_and_without_tools`,
`a_bad_tool_name_is_refused`, `a_command_run_with_tools_is_refused`, `an_unknown_tool_is_refused`,
`a_tool_that_brings_all_three_is_refused`), by `a_host_policys_bad_server_is_refused_with_the_cause` in
`crates/cicada-agents/tests/run.rs`, and by the rustdoc example of `McpServerConfig`. The run's and the agent
container's contract snapshots are recorded again at version 4 (`AGENTS_VERSION` stays 3). No guarantee row changes;
no doctest of the guides breaks.

## 1. MCP servers and a run's tools, for the agents guide

**Where.** `docs/guide/agents.md`, `The run spec and its catalog`: beside the egress profiles' and the server tools'
subsections, and the spec's bullet list.

**Text.** In the bullets: "`tools` (Claude Code only) names the tools of the catalog's MCP servers that the run may
use, each `<server>/<tool>`, such as `github/create_issue`."

Then, the substance:

- An MCP server gives an agent tools, such as GitHub's `create_issue`. A tool that needs a credential or the outside
  world never runs in the agent's container: the run's door reaches the server with the credential, and the agent
  never sees its URL or its credential.
- The catalog names each server under `[mcp.<server>]`, with its `url`, the `secret` that holds its credential (none
  for a server without one) and its `tools`. A server's name is 1 to 32 lowercase letters, digits and `-`, and not
  `app`, which is kept for the app's own tools. A tool's name is the one the server lists, 1 to 64 letters, digits, `_`
  and `-`; Claude Code names it `mcp__door__<server>__<tool>`, which must fit in the API's 64 characters, so a server
  with a long name leaves less room for its tools' names.
- Each tool's `marks` are required: the tool reaches whatever the server's credential opens, which Cicada cannot see,
  so the host says what each tool brings. A read-only tool on public data may be `[]`; one that reads issues others
  wrote is `untrusted`; one that writes somewhere others read is an `exit`; one that reads the host's private
  repositories is `private`. No default: a catalog with an unmarked tool fails to load.
- A spec asks for tools with `"tools": ["github/get_issue", "github/create_issue"]`. A bad name is refused with
  `tool.name`, a tool of a `command` spec with `tool.harness` (only a Claude Code run has a door), and a server or tool
  the catalog does not list with `tool.unknown`. A tool given twice is used once. A spec names tools, never a whole
  server, so the author and the trifecta rule see what each tool brings.
- Each tool's marks join the run's as `tool <server>/<tool>`. A tool marked with all three is refused alone
  (`trifecta`, naming it); one marked `[untrusted, exit]` is refused beside a private mount.
- A host's own policy sets `Resolved.tools` with `ResolvedServer::new(name, url, tools)` and its `secret`, and adds the
  tools' marks to `Resolved.marks` itself. The run checks the servers again by the catalog's rules, the reserved `app`
  included, and refuses a bad one with `tool.invalid` before its door starts.

A TOML example, the same as the rustdoc example of `McpServerConfig` (compiled there):

```toml
[mcp.github]
url = "https://api.githubcopilot.com/mcp/"
secret = "github-token"
[mcp.github.tools]
get_issue = { marks = ["untrusted"] }
create_issue = { marks = ["untrusted", "exit"] }
```

**Caveats.** Until `sandbox-mcp-run` lands, a run that asks for tools is accepted and its agent gets none. The marks
are the host's statement; Cicada cannot check them. The URL is kept as written: GitHub's ends in `/mcp/`.

## 2. The rules' list, for the agents guide

**Where.** `docs/guide/agents.md`, `The run spec and its catalog`, the paragraph that starts "The rules, in the order
they are checked".

**Text.** The spec's own rules gain `tool.name` and `tool.harness` after `egress.harness` and before
`changes.checkout`. The catalog's rules are now, in order: `image.unknown`, `mount.unknown`, `egress.unknown`,
`tool.unknown`, `limits.time`, `limits.cpu`, `limits.memory`, `limits.output`, `llm.model`, `llm.serverTool`,
`llm.budget` and `trifecta` last. The run's own rules gain `tool.invalid` after `egress.invalid`.

## 3. Upgrade to 0.37.0

**Where.** `docs/how-to/upgrading.md`, the 0.37.0 section.

**Text.** Host code that matches on `Refusal.rule` meets `tool.name`, `tool.harness`, `tool.unknown` and
`tool.invalid`. A host's own policy that wants tools sets `Resolved.tools` and the tools' marks itself.

## Blocking

None.

## Status

Built on `main` at `ca774cc3` (Describe sandbox-mcp-run). Checks run: `cargo fmt --all --check`;
`cargo clippy --workspace --all-targets -- -D warnings` and `cargo clippy -p cicada-agents --all-targets --all-features
-- -D warnings`; `cargo test --workspace` with PostgreSQL (5166 passed, 0 failed); `cargo test -p cicada-agents
--all-features` (174 passed, 0 failed); `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents --no-deps`;
`bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-mcp-catalog --strict`. All passed. All text above is
proposed; no protected prose was written.
