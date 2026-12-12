---
id: sandbox-egress-catalog.code.1
kind: code
change: sandbox-egress-catalog
round: 1
base: 7e32b29d95b45865a6e12721bb62fea3fc9bfa91
head: c7b62099b02ab80ba0d2e9f51529609d45a15668
built-by: claude-opus-5-5
requested: 2026-12-13T00:06:13+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-egress-catalog.code.1 <file>`.

## Note from the requester

Version: 0.37.0

Builder claude-opus-5-5, head c7b62099b02ab80ba0d2e9f51529609d45a15668, 3 commits on main 7e32b29d.

Tasks: all 5. 1 RunSpec.egress with egress.name. 2 EgressProfile, EgressEntry (with a schema, checked through
EgressHost::check), CatalogConfig.egress, egress.unknown, the LLM upstream's host refused on any port, ResolvedEgress
and Resolved.egress. 3 Mark, Marks with a public check, MountConfig.marks, the profiles' default marks,
Resolved.marks, the trifecta refusal after the limits and before llm.*. 4 the rules list on Refusal. 5 changelog
(summary sentence, Added entry), handoff; both contract snapshots deleted and recorded again at version 4,
AGENTS_VERSION stays 3.

Checks: cargo test --workspace with PostgreSQL 5135 passed; cargo test -p cicada-agents --all-features 148; fmt;
clippy -D warnings; cargo doc -p cicada-agents --no-deps -D warnings; feature-builds.sh; openspec validate --strict.
Not run: gate, E2E (no task asks for it).

Departures: none. Added the `url` dependency to read the upstream's host. Builder's choices: a profile's marks is an
Option (absent gives the defaults); empty marks, no egress and default mount marks are left out of the JSON;
EgressProfile::counted_marks() returns the marks the rule counts, exit always in.

Example (tests/egress.rs): a mount mirror (private by default) and a profile registries (untrusted and exit by default)
refused with trifecta: "the run would hold private data (mount mirror), read untrusted content (egress registries) and
have a way out (egress registries): ...".

Breaking: none. Docs: handed off, no blockers (agents guide section, its rules list, the upgrade note; its TOML example
checked by the_guides_catalog_refuses_and_resolves).
