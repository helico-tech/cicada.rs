# Docs handoff for agent-spec

Version: 0.36.0. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

A new crate, `crates/cicada-agents`, starts the agent run of the agent sandbox (ADR 0097) with the run's spec and its
check. Pure code: no actor, no container, no flow contract yet; it depends on `cicada` (for `serde_duration`) and on no
other Cicada crate. Its public items: `RunSpec` (with `RunSpec::new` and `RunSpec::check`), `HarnessSpec`, `Checkout`,
`PartialLimits`, `MAX_SPEC_BYTES`, `MAX_SPEC_DEPTH`; the trait `RunPolicy`, `PolicyError`, `Refusal`, `Author`,
`Resolved`, `ResolvedImage`, `ResolvedMount`, `ResolvedCheckout`, `Limits`, `Pull`, `MountKind`; and `Catalog`,
`CatalogConfig`, `ImageConfig`, `MountConfig`, `LimitsConfig`, `GroupConfig`, `CatalogError`. The rustdoc of `Refusal`
lists the ready-made rules. Proven by `crates/cicada-agents/tests/spec.rs` and `tests/catalog.rs`, and by the crate's
three doc examples. No guarantee row changes. No doc block of a guide breaks.

## 1. A guide for agent runs: its first section

**Where.** A new guide, `docs/guide/agents.md` (the design leaves the name to you; not `docs/agents.md`, which routes
consumers' agents), first section `The run spec and its catalog`; linked from `docs/README.md` with the other guides.
**Text.** An agent run takes one fixed spec. An author writes it as plain camelCase JSON, `RunSpec`:

```json
{"harness": {"kind": "command", "argv": ["sh", "-c", "make test > /out/report.txt"]},
 "image": "node-agent", "prompt": "Run the tests and report",
 "instructions": {"AGENTS.md": "Be brief."}, "skills": {"review": {"SKILL.md": "…"}},
 "inputs": {"task.json": "{\"id\": 7}"}, "mounts": ["mirror"],
 "checkout": {"mount": "mirror", "commit": "4f2a9c1"},
 "limits": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296, "outputBytes": 104857600},
 "outputSchema": {"type": "object", "required": ["summary"]}}
```

`harness` is `{"kind": "claudeCode", "model"?, "maxTurns"?}` or `{"kind": "command", "argv"}`. Only `harness`, `image`
and `prompt` are required. The image and the mounts are names in the host's catalog: a spec holds no secret, image
reference, host, path or URL. `instructions` and `inputs` map a file name to its text (text only for now); `skills` map
a skill name to its files. A field the spec does not know fails to parse.

The host checks a spec for its author with a `RunPolicy`: `policy.check(&spec, &author).await` gives a `Resolved` (the
image reference, the mounts read-only at their targets, the checkout, and every limit set), or a `PolicyError`:
`Refused(Refusal)` with a fixed `rule` such as `image.unknown` or `limits.time` and a `message` that names the item, or
`Unavailable` when a host's own policy cannot answer now. The ready-made policy is `Catalog`, built from config a host
writes in Rust or reads from TOML (the TOML block is the doc example of `CatalogConfig` in
`crates/cicada-agents/src/catalog.rs`; the refusal example is the crate doc example in `src/lib.rs`):

```toml
[images.node-agent]
reference = "registry.example.com/agents/node@sha256:…"
[mounts.mirror]
kind = "volume"
source = "factory-mirror"
target = "/mnt/mirror"
[limits]
default = { time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }
max = { time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }
[groups.admins.max]
time = "PT8H"
```

An author's maximum per limit is the largest of their groups' that set it, else the catalog's; a limit the spec does
not set takes the lower of the default and that maximum. A spec that asks for 3 hours from an author in no such group
is refused with `limits.time` and the message `time PT3H: over the author's maximum, PT2H`. The list of rules, in the
order they are checked, is on `Refusal` in the rustdoc (`spec.size`, `spec.text`, `spec.depth`, `input.name`,
`input.reserved`, `instruction.name`, `skill.name`, `skill.path`, `harness.argv`, `checkout.commit`, `checkout.mount`,
`schema.invalid`, then the catalog's `image.unknown`, `mount.unknown`, `limits.time`, `limits.cpu`, `limits.memory`,
`limits.output`).
**Caveats.** No run exists yet: `agent-run` adds it. Images and mounts are open to every author; a host that keeps one
for a group wraps `Catalog` in its own `RunPolicy`. A group with a lower maximum lowers it for its members on purpose:
put guests in no other group that sets the limit. Limits have floors, as Docker reads 0 as no limit: time and output
above 0, `cpuMillis` at least 10, `memoryBytes` at least 6 MiB. `Catalog::new` refuses a mount target in or over
`/in`, `/out`, `/work`, `/tmp` or another mount. A mount named twice in a spec is mounted once.

## 2. The crate in the map

**Where.** `AGENTS.md`, `Map`: a row after `crates/cicada-sandbox`.
**Text.** `crates/cicada-agents` | The agent run (ADR 0097), so far its spec and check: `spec` (`RunSpec`,
`HarnessSpec`, `Checkout`, `PartialLimits`, and `RunSpec::check`, the spec's own rules), `policy` (the `RunPolicy`
trait, `PolicyError`, `Refusal` with the list of rules, `Author`, `Resolved` and its parts, `Limits`, `Pull`,
`MountKind`), `catalog` (`Catalog`, the ready-made policy, and its `CatalogConfig`); depends on no Cicada crate but
`cicada`.
**Caveats.** None.

## 3. The crate lists

**Where.** `README.md`, the table of crates (the row of `cicada-containers`); and the crate list in the `description`
of `skills/cicada/SKILL.md` with its route table, once the guide of item 1 exists.
**Text.** README: `| Agent runs: the spec and its check (optional) | `cicada-agents` | <the guide of item 1> |`.
SKILL.md: add `cicada-agents` to the crates of the description, and a route `Agent runs: the run spec, its check and
the catalog | docs/guide/agents.md, crates/cicada-agents`. The resolver's `PACKAGES` in
`skills/cicada/scripts/cicada_source.py` lists no sandbox crate yet and the skill tests do not ask for one: add
`cicada-agents` there with the route.
**Caveats.** None.

## Blocking

None.

## Status

Ran `cargo fmt --all --check`, `cargo clippy --workspace --all-targets`, `cargo clippy -p cicada-agents --all-targets
--all-features -- -D warnings`, `cargo test -p cicada-agents --all-features`, `cargo test -p cicada-examples --test
docs` and `--test skill`, `bash scripts/ci/dependency-trees.sh`, `cargo deny check advisories` and `openspec validate
agent-spec --strict`; results in the builder's report. All items above are proposed text; no prose is written yet.
