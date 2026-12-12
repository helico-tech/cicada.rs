# Proposal

## Why

Some runs must reach hosts besides the LLM, such as a package registry or a documentation site. ADR 0097 lets the door
pass them by name when the run's egress profile lists them, and nothing else.

## What Changes

- The door serves an HTTP `CONNECT` proxy for the hosts of the run's egress profile, by name, without breaking TLS. It
  refuses private addresses unless the catalog names them, and resolves names itself.
- The runner sets `HTTPS_PROXY` and `HTTP_PROXY` for the agent program.
- The catalog's egress profiles: named lists of hosts, with their trifecta marks.
- The trifecta rule (ADR 0097, part 2), the first change with an `exit`: the catalog marks mounts, input kinds and
  egress profiles `private`, `untrusted` or `exit`, and refuses a run that has all three (moved from `agent-spec`,
  2026-12-12, as no part before this one brings an `exit`).
- Each refused connection becomes an event in the run's transcript.

## To decide

- Wildcards in host names, and ports other than 443.
- Whether plain HTTP is passed at all.

## Out of scope

- Credentials for these hosts: not in the first version (ADR 0097).
- Per-step rules inside one run.

## Findings to take

From the recording of the pinned Claude Code (`sandbox-door/recording.md`, 2026-12-12): WebFetch first asks
`api.anthropic.com` (`/api/web/domain_info`) whether a domain may be fetched and refuses every page without an answer,
so a host that allows web hosts must also let that one through (or set Claude Code's `skipWebFetchPreflight`); with
nonessential traffic off, as the runner sets it, that check is the only other host Claude Code tries.

From `sandbox-door-llm`'s design review 1: with an `HTTP_PROXY` in the agent's environment (an image's, or this
change's), Claude Code would send its calls to `http://door:8080` through that proxy: the runner sets `NO_PROXY` to
the door's host whenever a proxy is set.

## Order

After `sandbox-door-usage`. Before `sandbox-door-mcp`.

## Impact

Crates: cicada-sandbox, cicada-agents.

Docker tests: a listed host passes, an unlisted host and a private address are refused.
