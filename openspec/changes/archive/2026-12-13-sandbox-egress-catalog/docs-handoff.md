# Docs handoff for sandbox-egress-catalog

Version: 0.37.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A run's spec may name an egress profile of the catalog: a named list of hosts besides the LLM that the run may reach
through its door's proxy. With it comes the trifecta rule: the catalog refuses, for every author and harness, a spec
whose mounts and profile together bring private data, untrusted content and a way out. Until `sandbox-egress-run`
gives the profile's hosts to the door and the agent its proxy, a run that names a profile is accepted and reaches no
host but the door. No existing catalog or spec behaves differently: a mount's default mark matters only with a
profile, which is new.

Public items, all in `cicada-agents`:

- `RunSpec.egress: Option<String>`, the profile's catalog name; JSON `egress`, left out when none.
- `CatalogConfig.egress: BTreeMap<String, EgressProfile>`; `EgressProfile` (`hosts`, `marks: Option<BTreeSet<Mark>>`)
  with `EgressProfile::new(hosts)` and `counted_marks()`; `EgressEntry` (`host`, `port` 443 by default, `private`)
  with `new`, `port` and `private`, a mirror of the door's `EgressHost` with a JSON schema.
- `MountConfig.marks: BTreeSet<Mark>`, `[private]` by default (and by `MountConfig::new`).
- `Mark` (`private`, `untrusted`, `exit`); `Marks` (`private`, `untrusted`, `exit`, each the list of parts such as
  `mount mirror` or `egress registries`) with `new`, `add`, `is_empty` and `check`, the rule itself.
- `Resolved.egress: Option<ResolvedEgress>` (`profile`, `hosts`) and `Resolved.marks: Marks`, both left out of the JSON
  when none or empty; `ResolvedEgress::new`. `Resolved::new` sets neither.
- New refusal rules: `egress.name` (the spec's own, after `checkout.mount`), `egress.unknown` (the catalog's, after
  `mount.unknown`) and `trifecta` (the catalog's, after the limits and before `llm.model`).
- `Catalog::new` fails with the entry `egress.<name>` for a profile without hosts, with a host the door would refuse,
  or, when the catalog has an LLM section, with the LLM upstream's host on any port.

Proven by `crates/cicada-agents/tests/egress.rs` (`a_known_profile_resolves_its_hosts_and_marks`,
`an_unknown_profile_is_refused`, `a_bad_profile_fails_to_load`, `private_data_and_a_way_out_are_refused`,
`a_mount_marked_public_or_a_trusted_profile_resolves`, `a_profile_is_always_a_way_out`,
`a_profile_that_reaches_private_addresses_is_refused_alone`, `marks_check_refuses_the_three`,
`the_marks_and_their_defaults_read_from_toml`, `the_guides_catalog_refuses_and_resolves`), `an_egress_profile_round_trips_and_a_bad_name_is_refused` in
`crates/cicada-agents/tests/spec.rs`, and the rustdoc example of `CatalogConfig`, which now has a mount marked `[]` and
a profile. The run's and the agent container's contract snapshots are recorded again at version 4 (`AGENTS_VERSION`
stays 3). No guarantee row changes; no doctest of the guides breaks.

## 1. Egress profiles and the trifecta rule, for the agents guide

**Where.** `docs/guide/agents.md`, a new subsection under `The run spec and its catalog`, after the `runtime`
paragraph and before the rules' list; and the spec's bullet list there.

**Text.** In the bullets: "`egress` names an egress profile of the catalog: the hosts the run may reach besides the
LLM." and `image`, `mounts` and `egress` are names in the host's catalog.

Then, the substance:

- An egress profile is a named list of hosts in the catalog's `[egress.<name>]`. Each entry is a DNS name, or `*.` and
  a name for every name below it (not the name itself), a `port` (443 by default) and `private` (false by default),
  which lets the name's private addresses (RFC 1918, `100.64.0.0/10`, `fc00::/7`) be used too and which a `*.` entry
  may not set. A spec picks at most one profile by name; any author may name any profile (a host that keeps one for a
  group wraps `Catalog`).
- The catalog checks each entry by the door's own rule when it loads: no IP address, no port 0. With an `llm`
  section, no profile may list the LLM upstream's host on any port, as the agent would then reach the LLM around its
  door, its budget and its run token.
- Marks: each mount and profile brings marks: `private` (private data), `untrusted` (content from others, which may
  carry instructions) and `exit` (a way to send data out). A mount is `private` by default, as it holds the host's
  data; a profile is `untrusted` and `exit` by default, and also `private` when one of its entries allows private
  addresses, which reach the host's network. A profile is always an `exit`, whatever its `marks` say. The prompt, the
  instructions, the skills and the inputs by value bring none: they are the author's own.
- The rule: a spec whose parts bring all three marks is refused with `trifecta`, for every author and harness, and the
  message names the parts behind each mark. To allow a run, the host marks one of the parts otherwise: `marks = []`
  on a mount of public data, `marks = ["exit"]` on a profile of hosts it trusts (a package registry it runs, say).
- A `command` setup run that needs a private mount and a profile (fetch dependencies for a private repository) is
  refused like a Claude Code one: mark the profile `["exit"]` when its hosts are trusted, or split the run.
- `Resolved.egress` holds the profile's name and hosts, and `Resolved.marks` the parts behind each mark; a host's own
  policy sets them itself (`Resolved::new` sets neither), and may call `Marks::check` for the rule.

A TOML example, loaded with an image and limits and checked with the three specs below by
`the_guides_catalog_refuses_and_resolves` in `crates/cicada-agents/tests/egress.rs`; as a Rust block it compiles like
`CatalogConfig`'s rustdoc example:

```toml
[mounts.mirror]          # private by default
kind = "volume"
source = "factory-mirror"
target = "/mnt/mirror"

[mounts.docs]            # public data: no marks
kind = "bind"
source = "/srv/docs"
target = "/mnt/docs"
marks = []

[egress.registries]      # untrusted and exit by default
hosts = [{ host = "registry.npmjs.org" }, { host = "*.crates.io" }, { host = "proxy.golang.org", port = 8443 }]

[egress.internal-registry]   # trusted: only a way out
hosts = [{ host = "npm.corp.example.com", private = true }]
marks = ["exit"]
```

With it, `{"mounts": ["mirror"], "egress": "registries"}` is refused (`trifecta`: private data (mount mirror),
untrusted content (egress registries), a way out (egress registries)); `{"mounts": ["docs"], "egress": "registries"}`
and `{"mounts": ["mirror"], "egress": "internal-registry"}` resolve.

**Caveats.** Until `sandbox-egress-run` lands, a run that names a profile reaches no host but its door: the agent has
no proxy yet. The rule judges the catalog's marks only; marks are the host's statement about its data, not something
Cicada can check. Inputs by reference (`agent-inputs`) and tools (`sandbox-server-tools`, `sandbox-door-mcp`) will add
their marks when they come.

## 2. The rules' list, for the agents guide

**Where.** `docs/guide/agents.md`, `The run spec and its catalog`, the paragraph that starts "The rules, in the order
they are checked" (lines 118 to 122).

**Text.** In the spec's own check, `egress.name` after `checkout.mount`; in the catalog's, `egress.unknown` after
`mount.unknown`, and `trifecta` after `limits.output` and before the `llm.*` rules. The list on `Refusal` in the
rustdoc has them in place.

## 3. Upgrade to 0.37.0

**Where.** `docs/how-to/upgrading.md`, the 0.37.0 section.

**Text.** Nothing to do for an existing catalog or spec. Host code that matches on `Refusal.rule` meets `egress.name`,
`egress.unknown` and `trifecta`. A host's own policy that builds `Resolved` with `Resolved::new` gives no egress and
no marks; one that wants profiles sets `Resolved.egress` and runs `Marks::check` itself.

## Blocking

None.

## Status

Built on `main` at `7e32b29d` (Archive sandbox-door-usage). Checks run: `cargo fmt --all --check`;
`cargo clippy --workspace --all-targets -- -D warnings` and `cargo clippy -p cicada-agents --all-targets --all-features
-- -D warnings`; `cargo test --workspace` with PostgreSQL (5135 passed, 0 failed), and `cargo test -p cicada-agents
--all-features` again after the last test (148 passed); `RUSTDOCFLAGS="-D warnings" cargo doc -p cicada-agents
--no-deps`; `bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-egress-catalog --strict`. All passed.
All text above is proposed; no protected prose was written.
