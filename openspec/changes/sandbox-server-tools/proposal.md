# Proposal

## Why

The door lets a server tool through only when its config names the tool's type prefix (`sandbox-door`), but nothing
fills that list: the catalog has no server tools and the spec cannot ask for one. A server tool such as `web_search`
or `web_fetch` reads the world and can carry data out, so the trifecta rule must see it. Split from
`sandbox-egress-catalog` on 2026-12-12.

## What Changes

- The catalog's LLM section names server tools by type prefix, each with its marks (`untrusted` and `exit` by
  default).
- A `claudeCode` spec asks for server tools by name; the catalog refuses an unknown one and counts their marks in the
  trifecta rule.
- The node writes the run's server tools into the door's config.

## Decided

In `design.md`, in the change loop (2026-12-13): keyed by the door's type prefix, `[untrusted, exit]` by default and
always an `exit`; the spec asks by name; no cap of its own. The door is unchanged: a server tool's own blocks wait for
the recorded real-API run to show whether Claude Code sends them back.

## Order

After `sandbox-egress-run`. Before `sandbox-mcp-catalog`.

## Impact

Crates: cicada-agents.
