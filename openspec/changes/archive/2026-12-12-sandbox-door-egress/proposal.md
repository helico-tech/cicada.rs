# Proposal

## Why

Some runs must reach hosts besides the LLM, such as a package registry or a documentation site. ADR 0097 (part 7) lets
the door pass them by name when the run's egress profile lists them, and nothing else. This change is the door's half:
the proxy. Split on 2026-12-12, in the change loop, into this change, `sandbox-egress-catalog` (the profile in the spec
and the trifecta rule) and `sandbox-egress-run` (the node and the runner use it).

## What Changes

- The door serves an HTTP `CONNECT` proxy behind the run token for the hosts its config lists, by name, without
  breaking TLS. It resolves names itself, connects only to the addresses it checked, and refuses private addresses
  unless the config allows them for that host.
- Plain HTTP through the door is refused.
- The door's usage counts the tunnels it opened and the hosts it refused.

## Decided

In `design.md`, in the change loop (2026-12-12): exact names and a leading `*.` wildcard, any port the entry names
(443 by default); no plain HTTP; the token as the password of `Proxy-Authorization: Basic`; at most 64 tunnels at once.

## Out of scope

- The catalog's profiles and the trifecta rule (`sandbox-egress-catalog`); the node writing the hosts into the door's
  config, the runner's proxy variables and the E2E test (`sandbox-egress-run`).
- Credentials for these hosts (ADR 0097: not in the first version); per-step rules inside one run.
- Each refused connection as an event in the run's transcript: the door's stream is not followed; the usage counts
  the refused hosts instead.

## Order

After `sandbox-door-usage`. Before `sandbox-egress-catalog`.

## Impact

Crates: cicada-sandbox.

A new section of `DoorFile` and of `DoorUsage`, both in format 1 (an empty profile is not written).
