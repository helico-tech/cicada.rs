# Design

A run's egress profile and the trifecta rule (ADR 0097, parts 1 and 2), in the catalog. The door's proxy is landed or
landing (`sandbox-door-egress`); the node gives the door the profile and the runner points the agent at it in
`sandbox-egress-run`. Crate: `cicada-agents`. Version: the unreleased one.

## Decisions

1. **The spec.** `RunSpec.egress: Option<String>`, a catalog name; a bad name is refused by the spec's own check with
   a new `egress.name`, after `checkout.mount`. The catalog refuses an unknown one with `egress.unknown`, after
   `mount.unknown`. Any author may name any profile: access per group comes when a host asks for it. Not taken: hosts
   in the spec, which ADR 0097 rules out (no host an author typed).

2. **The profiles.** `CatalogConfig.egress: BTreeMap<String, EgressProfile>`, `EgressProfile { hosts, marks }`:
   `hosts` at least one `EgressEntry { host, port, private }`, this crate's own copy of the door's `EgressHost` with a
   schema, as `ModelPrices` is of `Price` (round 1, note 1), checked by converting it and calling
   `EgressHost::check` when the catalog is made, so the door never meets an entry it refuses. With an `llm` section, a
   profile may not list the LLM upstream's host on any port (by `matches`): the agent would reach the LLM around the
   door and its budget, with a key an injected text gives it (round 1, note 4).

3. **The marks.** `Mark`: `private`, `untrusted`, `exit`. A mount's `marks` default to `[private]`, as a host's mount
   holds the host's data; a profile's to `[untrusted, exit]`, and to `[private, untrusted, exit]` when one of its
   entries allows private addresses, which reach the host's network (round 1, B2). A profile is an `exit` whatever its
   list says, since any request carries data out. A host writes `marks = []` on a mount (or `[exit]` on a profile) to
   say less. The checkout counts by its mount's marks, as its mount is in `mounts`. The prompt, the instructions, the
   skills and the inputs by value count as none: they are the author's own, and the policy decides what an author may
   do (round 1, Q1, decided in the loop). Not taken: no marks by default, which protects nothing when a host forgets
   them; marks required everywhere, which breaks every catalog for a safe default.

4. **The rule.** After the limits, before `llm.*`, the catalog gathers `Marks { private, untrusted, exit }`, each the
   list of the parts that brought it (`mount mirror`, `egress registries`), and refuses with `trifecta` when all three
   are there, naming those parts, for every author and harness (round 1, Q2: a `command` run with a private mount and
   a profile is refused unless the host marks one of them; the handoff says what to mark). `Marks::check` is public,
   so the run calls it again when inputs by reference add their marks (`agent-inputs`), and tools join it when they
   come (`sandbox-server-tools`, `sandbox-door-mcp`).

5. **The answer.** `Resolved.marks: Marks` (default empty, so a host's own policy and a run checked before this
   change hold none) and `Resolved.egress: Option<ResolvedEgress { profile, hosts }>`, both `#[non_exhaustive]` with
   `new`; `Resolved::new` sets neither (round 1, B1). Until `sandbox-egress-run` the run gives the agent no route to
   the hosts: a run that names a profile is accepted and reaches no host but the door.

## Tests

`cicada-agents`: a spec with a known profile resolves its hosts and marks; an unknown one is refused
(`egress.unknown`), a bad name too (`egress.name`); a catalog with a bad host, a profile without hosts, or a profile
that lists the LLM upstream's host on another port fails to load; a private mount with the default profile is refused
(`trifecta`, naming the mount and the profile); the same with the mount's `marks = []`, or the profile's
`marks = [exit]`, resolves; a profile with a `private` entry and no mount is refused; a private mount, a mount marked
`[untrusted]` and a profile marked `[]` are refused (the profile still an `exit`); a `command` spec is refused as a
`claudeCode` one; `Marks::check` refuses the three; the defaults read from TOML. The spec's JSON with `egress`
round-trips; without it, as before.

## Breakage

- No catalog or spec behaves differently: a mount's default mark matters only with a profile, which is new (round 1,
  note 5). `RunSpec` gains `egress` and `Resolved` `marks` and `egress` (a field-by-field builder adds them). New
  public items: `EgressProfile`, `EgressEntry`, `Mark`, `Marks`, `MountConfig.marks`, `CatalogConfig.egress`,
  `ResolvedEgress`. The contract snapshots are regenerated; `AGENTS_VERSION` rises again only if 0.37.0 is released
  before this lands.
- Handoff: the agents guide (profiles, marks and the rule with a TOML example, what to mark for a `command` setup
  run, and the list of rules at its line 121 with `egress.name`, `egress.unknown` and `trifecta` in their places), and
  the line that the run uses the profile from `sandbox-egress-run` on.

## Design review

Round 1 (`sandbox-egress-catalog.design.1`, not yet): B1 `Resolved.marks` and a public `Marks::check` for the run; B2
a profile with a `private` entry counts as `private`. Notes taken: `EgressEntry` with a schema; the rules' names and
places; the scenario's outcome; the LLM host on any port; no checkout test, no BREAKING. Q1 and Q2, decided in the
loop: inputs by value and skills count as none; the rule covers `command` runs.
