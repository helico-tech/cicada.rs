# Proposal

## Why

With the door's proxy (`sandbox-door-egress`) and the catalog's profiles (`sandbox-egress-catalog`), a run must use
them: the node gives the door the profile's hosts, and the agent's programs send their traffic through it. Split from
`sandbox-door-egress` on 2026-12-12.

## What Changes

- The node writes `Resolved.egress` into the door's config.
- The runner sets `HTTPS_PROXY` and `HTTP_PROXY` to the door, with the run token, for the agent program of every run
  with a door, and `NO_PROXY` to the door's host so that Claude Code's calls to `http://door:8080` do not go through
  the proxy.
- The run's end reports the door's egress counts (tunnels, refused hosts).
- E2E: a listed host passes, an unlisted host and a private address are refused.

## Decided

In `design.md`, in the change loop (2026-12-12): only a Claude Code run gets egress (a `command` spec with a profile
is refused, `sandbox-door-command` later); all four proxy variables and `NO_PROXY` for every run with a door, no flag
in the run file; WebFetch's preflight off in every Claude Code run; `egress.invalid` at the run's check; the end's own
`egress`; the pinned Claude Code recorded.

## Findings to take

From `sandbox-door-llm`'s design review 1: with an `HTTP_PROXY` in the agent's environment (an image's, or this
change's), Claude Code would send its calls to `http://door:8080` through that proxy: the runner sets `NO_PROXY` to
the door's host whenever a proxy is set.

From the recording of the pinned Claude Code (`sandbox-door/recording.md`, 2026-12-12), moved here from
`sandbox-egress-catalog`: WebFetch first asks `api.anthropic.com` (`/api/web/domain_info`) whether a domain may be
fetched and refuses every page without an answer; the catalog refuses the LLM upstream's host in a profile, so the
runner sets Claude Code's `skipWebFetchPreflight` when the run has a profile.

## Order

After `sandbox-egress-catalog`. Before `sandbox-server-tools`.

## Impact

Crates: cicada-agents, cicada-sandbox, cicada-e2e.

Docker tests: a listed host passes, an unlisted host and a private address are refused.
