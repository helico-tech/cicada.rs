# Design

A run's egress profile and the trifecta rule (ADR 0097, parts 1 and 2), in the catalog only. The door's proxy is
landed or landing (`sandbox-door-egress`); the node gives the door the profile and the runner points the agent at it
in `sandbox-egress-run`. Crate: `cicada-agents`. Version: the unreleased one.

## Decisions

1. **The spec.** `RunSpec.egress: Option<String>`, a catalog name, checked by the spec's own name rule. The catalog
   refuses an unknown one with `egress.unknown`. Any author may name any profile: access per group comes when a host
   asks for it. Not taken: hosts in the spec, which ADR 0097 rules out (no host an author typed).

2. **The profiles.** `CatalogConfig.egress: BTreeMap<String, EgressProfile>`, `EgressProfile { hosts, marks }`:
   `hosts` at least one `cicada_sandbox::door::EgressHost`, each checked by `EgressHost::check` when the catalog is
   made, so the door never meets an entry it refuses. With an `llm` section, a profile may not list the LLM
   upstream's host (by `matches`): the agent would reach the LLM around the door and its budget, with a key an
   injected text gives it.

3. **The marks.** `Mark`: `private`, `untrusted`, `exit`. A mount's `marks` default to `[private]`, as a host's mount
   holds the host's data; a profile's default to `[untrusted, exit]`, and a profile is an `exit` whatever its list
   says, since any request carries data out. A host writes `marks = []` on a mount (or `[exit]` on a profile) to say
   less. The checkout counts by its mount's marks. The prompt and the instructions count as none: they are the
   author's own, and the policy decides what an author may do. Not taken: no marks by default, which protects nothing
   when a host forgets them; marks required everywhere, which breaks every catalog for a safe default.

4. **The rule.** After the names resolve, the catalog takes the union of the marks of the spec's mounts and its
   profile; with all three it refuses with `trifecta`, naming the parts that brought each mark, for every author.
   Input kinds (`agent-inputs`) and tools (`sandbox-server-tools`, `sandbox-door-mcp`) join the union when they come.

5. **The answer.** `Resolved.egress: Option<ResolvedEgress { profile, hosts }>`, `#[non_exhaustive]`, with
   `ResolvedEgress::new`; `Resolved::new` sets none. Until `sandbox-egress-run` the run gives the agent no route to
   them: a run that names a profile is accepted and reaches no host but the door.

## Tests

`cicada-agents`: a spec with a known profile resolves its hosts; an unknown one is refused (`egress.unknown`); a
catalog with a bad host, a profile without hosts, or a profile that lists the LLM upstream's host fails to load; a
private mount with the default profile is refused (`trifecta`, naming the mount and the profile); the same with the
mount's `marks = []`, or the profile's `marks = [exit]`, resolves; a checkout's mount counts; a profile marked `[]`
still counts as `exit`; the defaults read from TOML. The spec's JSON with `egress` round-trips; without it, as
before.

## Breakage

- **BREAKING** (in 0.37.0, already breaking): a catalog's mounts are `private` by default; a run with a mount and a
  profile is refused until the host marks one of them. `RunSpec` gains `egress` (a field-by-field builder adds it).
  New public items: `EgressProfile`, `Mark`, `MountConfig.marks`, `CatalogConfig.egress`, `ResolvedEgress`,
  `Resolved.egress`. The contract snapshots are regenerated; `AGENTS_VERSION` rises again only if 0.37.0 is released
  before this lands.
- Handoff: the agents guide (profiles, marks and the rule, with a TOML example), and the line that the run uses the
  profile from `sandbox-egress-run` on.
