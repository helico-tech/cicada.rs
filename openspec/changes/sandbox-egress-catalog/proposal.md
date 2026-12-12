# Proposal

## Why

A run's spec names an egress profile, a catalog name (ADR 0097, part 1), and the catalog resolves it to hosts; with
the first way out comes the trifecta rule (part 2): a run that holds private data, reads untrusted content and has a
way to send data out is refused, for every author. Split from `sandbox-door-egress` on 2026-12-12.

## What Changes

- `RunSpec.egress`: an optional profile name. The catalog's egress profiles: named lists of hosts (a name or a `*.`
  wildcard, a port, whether private addresses are allowed), with their trifecta marks.
- The catalog marks mounts and egress profiles `private`, `untrusted` or `exit`, and refuses a run that has all
  three, naming the rule. Input kinds (`agent-inputs`) and tools (`sandbox-server-tools`, `sandbox-door-mcp`) take
  marks when they come.
- `Resolved.egress`: the profile's hosts, for the node to give the door.

## Decided

In `design.md`, in the change loop (2026-12-12): mounts `private` and profiles `untrusted` and `exit` by default, a
profile always an `exit`; the prompt counts as none; a profile may not list the LLM upstream's host; any author may
name any profile. Server tools moved to `sandbox-server-tools`; WebFetch's preflight to `sandbox-egress-run`.

## Order

After `sandbox-door-egress`. Before `sandbox-egress-run`.

## Impact

Crates: cicada-agents.

A new field of the run spec and new catalog config: the agent type's version rises if a release came between.
