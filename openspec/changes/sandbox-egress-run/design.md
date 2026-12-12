# Design

A run uses its egress profile (ADR 0097, part 7): the node gives the door the profile's hosts, the runner points the
agent's programs at the door's proxy, and the run's end says what passed and what was refused. It builds on
`sandbox-door-egress` (the proxy), `sandbox-egress-catalog` (`Resolved.egress`) and `sandbox-door-usage` (the
`doorRead` step). Crates: `cicada-agents`, `cicada-sandbox`, `cicada-e2e`. Version: the unreleased one.

## Decisions

1. **Only a Claude Code run gets egress for now.** A `command` run has no door, and a door without an LLM needs an
   optional LLM part in `DoorFile`. The run's check step refuses a `command` spec with a profile with
   `egress.harness`, beside `llm.missing`; the catalog does not, as the limit is the run's. Not taken: a door for a
   `command` run now, which no host asks for yet; it is a later proposal, `sandbox-door-command`.

2. **The door's hosts.** `DoorRequest.egress: Vec<EgressHost>` (default empty), from `Resolved.egress`, written into
   `/in/door.json`'s `egress` by `DoorContainer::inputs`. The run's journal already holds `Resolved`, so a replay
   writes the same hosts.

3. **The agent's proxy.** `DoorAccess.egress: bool` (serde default false), true when the run has a profile. The
   runner then sets, for the agent program, `HTTPS_PROXY`, `https_proxy`, `HTTP_PROXY` and `http_proxy` to
   `http://run:<token>@<door host>:<port>`, so a plain-HTTP request gets the door's `403` rather than a time-out.
   Whenever the run file has a door, with or without a profile, it adds the door's host to `NO_PROXY` and `no_proxy`
   (after an image's own value, comma-separated), so Claude Code's calls to the door never go through a proxy, the
   door's or an image's, which the door would refuse in absolute form. Not taken: `HTTPS_PROXY` alone, which leaves
   plain HTTP to time out on the internal network.

4. **WebFetch's preflight.** The runner's `settings.json` for Claude Code sets `skipWebFetchPreflight: true` in every
   run: the preflight asks `api.anthropic.com`, which no profile may list (`sandbox-egress-catalog`), and without an
   answer WebFetch refuses every page. Without a profile WebFetch reaches nothing anyway.

5. **The end.** `doorRead` also copies the usage's `egress` into `RunEnd.egress: Option<RunEgress { tunnels,
   refusedHosts }>`; the refusals by rule are already in `RunEnd.llm.refusals`. Not taken: putting them in
   `RunEnd.llm`, which is the LLM's.

## Tests

`cicada-agents`: a `command` spec with a profile is refused (`egress.harness`); a Claude Code run's door inputs hold
the profile's hosts, and its agent's run file `egress: true`; without a profile, none and `false`; the end's `egress`
matches a `usage.json` with one; a replay writes the same hosts. `cicada-sandbox`: with `egress`, the program sees the
four proxy variables with the token and `NO_PROXY` with the door's host; without, `NO_PROXY` only; an image's
`NO_PROXY` is kept before the door's host; `settings.json` holds `skipWebFetchPreflight`. E2E (`AgentRunDockerTest`):
a test container on the egress network serves HTTP; the fake `claude` asks it through `HTTPS_PROXY` with
`curl --proxytunnel`: its name in the profile with `private` passes, another name and the same name without `private`
are refused, and the run's end counts one tunnel and the refused names.

## Breakage

- New public items: `DoorRequest.egress`, `DoorAccess.egress`, `RunEnd.egress`, `RunEgress`. The contract snapshots
  are regenerated; `AGENTS_VERSION` rises again only if 0.37.0 is released before this lands. An agent image built
  before this change refuses the run file's new field (`badInput`): images are rebuilt with the release, as the
  changelog's upgrade notes say for 0.37.0.
- Handoff: the agents guide (a profile in use: the proxy variables, what a tool needs to honour them, the refusals
  and `RunEnd.egress`), operations (the egress network must route out; a private host needs `private`; the door
  looks names up as absolute names, so a name only in the door's `/etc/hosts` does not resolve: give it in DNS;
  `sandbox-door-egress`'s code review 2).
