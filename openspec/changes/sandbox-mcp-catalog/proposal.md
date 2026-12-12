# Proposal

## Why

An app gives its agents tools from MCP servers, such as GitHub's, and a tool that needs a credential or the outside
world never runs in the agent's container (ADR 0097, parts 1, 2 and 7). The catalog names the servers a run may use
and which of their tools, and the trifecta rule sees them. Split from `sandbox-door-mcp` on 2026-12-13, in the change
loop, into this change, `sandbox-door-mcp` (the door's MCP endpoint), `sandbox-mcp-run` (the node and the runner use
it) and `sandbox-app-tools` (the app's own tools).

## What Changes

- The catalog's MCP servers: an `https` URL, the name of the secret that holds its credential, and the tools a run may
  use, each with its trifecta marks.
- `RunSpec.tools`: the tools a run asks for, by server and tool name; the catalog refuses an unknown one.
- The tools' marks join the trifecta rule; `Resolved.tools` holds the servers and tools for the node to give the door.

## Decided

In `design.md`, in the change loop (2026-12-13): a spec names tools, not whole servers; a tool is `private`,
`untrusted` and `exit` until the host marks it; `app`, `cicada` and `door` are reserved server names; a `command` spec
with tools is refused.

## Order

After `sandbox-server-tools`. Before `sandbox-door-mcp`.

## Impact

Crates: cicada-agents.
