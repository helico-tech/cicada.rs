# Design

A run uses its egress profile (ADR 0097, part 7): the node gives the door the profile's hosts, the runner points the
agent's programs at the door's proxy, and the run's end says what passed and what was refused. It builds on
`sandbox-door-egress` (the proxy), `sandbox-egress-catalog` (`Resolved.egress`) and `sandbox-door-usage` (the
`doorRead` step). Crates: `cicada-agents`, `cicada-sandbox`, `cicada-e2e`. Version: the unreleased one.

## Decisions

1. **Only a Claude Code run gets egress for now.** A `command` run has no door, and a door without an LLM needs an
   optional LLM part in `DoorFile`. The spec's own check refuses a `command` spec with a profile with
   `egress.harness`, after `egress.name`, so an author sees it when the spec is saved (round 1, note 1). Not taken: a
   door for a `command` run now, which no host asks for yet; it is a later proposal, `sandbox-door-command`.

2. **The door's hosts.** `DoorRequest.egress: Vec<EgressEntry>` (default empty; `sandbox-egress-catalog`'s copy with
   a schema, as `DoorRequest` has one), from `Resolved.egress`, converted to the door's `EgressHost` and written into
   `/in/door.json`'s `egress` by `DoorContainer::inputs` (round 1, B1). The run's journal already holds `Resolved`,
   so a replay writes the same hosts. The run's check step checks a resolved profile again, as it does the LLM
   (`llm.invalid`): each entry by `EgressHost::check`, and none on the LLM upstream's host, else `egress.invalid`,
   so a host's own policy cannot hand the door an entry it refuses at its start (round 1, B3).

3. **The agent's proxy.** For every run with a door, the runner sets, for the agent program, `HTTPS_PROXY`,
   `https_proxy`, `HTTP_PROXY` and `http_proxy` to `http://run:<token>@<door host>:<port>`, and adds the door's host
   to `NO_PROXY` and `no_proxy` (after an image's own value, comma-separated), so Claude Code's calls to the door
   never go through a proxy, the door's or an image's, which the door refuses in absolute form. Without a profile the
   door refuses every name, and `refusedHosts` shows the author which hosts the run asked for. A `command` run has no
   door and gets none of them. Not taken: a flag in the run file (round 1, note 2), which adds a field that every
   image must know for no gain; `HTTPS_PROXY` alone, which leaves plain HTTP to time out on the internal network.
   Code review 1: `NO_PROXY` and `no_proxy` both get one list, the image's entries of `NO_PROXY` then `no_proxy`
   (duplicates and empty entries dropped), then `localhost`, `127.0.0.1` and `::1` when missing, then the door's
   host: clients read one name or the other first, and loopback never leaves the container, so the agent's own local
   servers stay direct.

4. **WebFetch's preflight.** The runner's `settings.json` for Claude Code sets `skipWebFetchPreflight: true` in every
   Claude Code run, with a door or without (round 1, B2): the preflight asks `api.anthropic.com`, which no profile may
   list (`sandbox-egress-catalog`), and without an answer WebFetch refuses every page.

5. **The end.** `doorRead`'s journal, `DoorRead::Read`, gains `egress: Option<RunEgress>` (serde default), copied
   from the usage's `egress` into `RunEnd.egress: Option<RunEgress { tunnels, refusedHosts }>`; the refusals by rule,
   `egress*` among them, are already in `RunEnd.llm.refusals` (round 1, note 4). Not taken: the tunnels in
   `RunEnd.llm`, which is the LLM's.

6. **The pinned Claude Code, recorded.** A one-off recording, as `sandbox-door/recording.md` was, in this change's
   folder: the `claude-code` image's Claude Code, with the four proxy variables pointing at a local listener and
   `NO_PROXY` at the door's host, sends its calls to `ANTHROPIC_BASE_URL` in origin form straight to the door, and
   reads `skipWebFetchPreflight` (round 1, note 5). No key is needed: the listener answers with an error. If either
   fails, the builder stops and reports.

## Tests

`cicada-agents`: a `command` spec with a profile is refused (`egress.harness`); a resolved profile with a bad entry or
the LLM upstream's host is refused at the run's check (`egress.invalid`); a Claude Code run's door inputs hold the
profile's hosts, without a profile none; the end's `egress` matches a `usage.json` with one, and an old journal's
`DoorRead::Read` without it reads as none; a replay writes the same hosts. `cicada-sandbox`: with a door, the program
sees the four proxy variables with the token, and `NO_PROXY` and `no_proxy` both the merged list of decision 3, for an
image with only `NO_PROXY`, only `no_proxy`, both and neither; without a door, none of them; `settings.json` holds
`skipWebFetchPreflight` with a door and without.
E2E (`AgentRunDockerTest`): a test container on the egress network serves HTTP under two network aliases; the test
catalog's profile lists one alias with `private` and the other without, marked `[exit]` so the trifecta rule lets it
through with no mount; the fake `claude` (its image gains a client that can ask a proxy for a tunnel, such as `curl`)
asks both through `HTTPS_PROXY` and a third name too: the first passes, the second is refused `egressPrivate`, the
third `egressHost`, and the run's end counts one tunnel and the two refused names.

## Breakage

- New public items: `DoorRequest.egress`, `RunEnd.egress`, `RunEgress`; new rules `egress.harness` and
  `egress.invalid`, in the list on `Refusal`. The contract snapshots are regenerated; `AGENTS_VERSION` rises again
  only if 0.37.0 is released before this lands. The run file is unchanged: an older image runs, without the proxy
  variables.
- Handoff: the agents guide (a profile in use: the proxy variables, what a tool needs to honour them, the refusals
  and `RunEnd.egress`), operations (the egress network must route out; a private host needs `private`; the door
  looks names up as absolute names, so a name only in the door's `/etc/hosts` does not resolve: give it in DNS;
  `sandbox-door-egress`'s code review 2).

## Design review

Round 1 (`sandbox-egress-run.design.1`, not yet): B1 the hosts as `EgressEntry`; B2 the preflight off in every Claude
Code run, in the spec too; B3 `egress.invalid` at the run's check. Notes taken: `egress.harness` in the spec's own
check; no flag in the run file, the proxy for every run with a door; the E2E's client, two aliases and the `[exit]`
mark; `RunEnd.egress` through `DoorRead::Read`; the pinned Claude Code recorded.
