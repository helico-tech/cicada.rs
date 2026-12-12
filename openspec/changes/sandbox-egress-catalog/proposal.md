# Proposal

## Why

A run's spec names an egress profile, a catalog name (ADR 0097, part 1), and the catalog resolves it to hosts; with
the first way out comes the trifecta rule (part 2): a run that holds private data, reads untrusted content and has a
way to send data out is refused, for every author. Split from `sandbox-door-egress` on 2026-12-12.

## What Changes

- `RunSpec.egress`: an optional profile name. The catalog's egress profiles: named lists of hosts (a name or a `*.`
  wildcard, a port, whether private addresses are allowed), with their trifecta marks.
- The catalog marks mounts and egress profiles `private`, `untrusted` or `exit`, and refuses a run that has all
  three, naming the rule. Input kinds (`agent-inputs`) and tools (`sandbox-door-mcp`) take marks when they come.
- `Resolved.egress`: the profile's hosts, for the node to give the door.
- The catalog's server tools (`web_search`, `web_fetch` and the like, which the door lets through by prefix): named
  and marked as profiles are, so that the trifecta rule sees them.

## To decide

- Whether the spec's prompt or the checkout count as `untrusted` by default.
- Whether a profile without marks is refused, or counts as all three.

## Findings to take

From the recording of the pinned Claude Code (`sandbox-door/recording.md`, 2026-12-12): WebFetch first asks
`api.anthropic.com` (`/api/web/domain_info`) whether a domain may be fetched and refuses every page without an answer,
so a profile that allows web hosts must also let that one through (or the run sets Claude Code's
`skipWebFetchPreflight`); with nonessential traffic off, as the runner sets it, that check is the only other host
Claude Code tries.

## Order

After `sandbox-door-egress`. Before `sandbox-egress-run`.

## Impact

Crates: cicada-agents.

A new field of the run spec and new catalog config: the agent type's version rises if a release came between.
