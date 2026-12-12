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

## To decide

- Whether a server tool's estimated cost needs its own cap.

## Order

After `sandbox-egress-run`. Before `sandbox-door-mcp`.

## Impact

Crates: cicada-agents.
