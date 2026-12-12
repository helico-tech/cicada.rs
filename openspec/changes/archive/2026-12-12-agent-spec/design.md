# Design

The crate `cicada-agents` starts with the run's spec and its check (ADR 0097, parts 1 and 2). Pure code: no actor, no
container, no flow contract yet. Version: the next patch, nothing breaks.

## Decisions

1. **A new crate** `cicada-agents`, depending on `cicada` (`serde_duration`), `serde`, `serde_json`, `jsonschema` and
   `async-trait`; no other crate depends on it. Not yet on `cicada-containers` (review B3): ADR 0056 lets no library
   crate depend on it, and its `MountKind` and `PullPolicy` have no serde. The crate has its own serde enums
   (`MountKind {volume, bind}`, `Pull {ifMissing, never, always}`); `agent-run` adds the dependency, maps them, and
   gives `scripts/ci/dependency-trees.sh` its exemption as ADR 0097 decided. Not yet on `cicada-sandbox` either.

2. **`RunSpec`**, camelCase JSON; unknown fields refused, so a typo is not silently dropped:

   ```json
   {"harness": {"kind": "command", "argv": ["sh", "-c", "make test > /out/report.txt"]},
    "image": "node-agent", "prompt": "Run the tests and report",
    "instructions": {"AGENTS.md": "Be brief."}, "skills": {"review": {"SKILL.md": "…"}},
    "inputs": {"task.json": "{\"id\": 7}"}, "mounts": ["mirror"],
    "checkout": {"mount": "mirror", "commit": "4f2a9c1"},
    "limits": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296, "outputBytes": 104857600},
    "outputSchema": {"type": "object", "required": ["summary"]}}
   ```

   `harness` is `claudeCode {model?, maxTurns?}` or `command {argv}`, the names `cicada-sandbox`'s `RunFile` uses.
   Only `harness`, `image` and `prompt` are required. `instructions` and `inputs` map a file name to its text;
   `skills` map a skill name to its files (relative path to text). Text only: binary inputs come by reference
   (`agent-inputs`). Durations use `cicada::time::serde_duration`, as the ready-made actors' contracts do. Not taken:
   lists of `{name, text}` (keys can repeat).

3. **The spec checks itself** (`RunSpec::check`, no policy needed), in this order, and answers the first refusal. A
   field the spec does not know fails to parse (a serde error, the host's to show), not a refusal. The rules:
   - `spec.size`: the spec's JSON is at most 256 KiB, all of it, as it lives in the run's state (review B2);
     `spec.text`: no NUL character in any string or key; `spec.depth`: at most 32 arrays and objects inside each
     other, within the state's 64 (`cicada::runtime::limits`).
   - `input.name`, `instruction.name`, `skill.name`: a name matches `[A-Za-z0-9][A-Za-z0-9._-]{0,99}`; an instruction
     name also ends in `.md`, as the runner reads only those. `input.reserved`: `run.json`, `instructions` and `skills`
     are the runner's own in `/in` (review B5). `skill.path`: a path is such names joined by `/`, at most 4 deep, and
     no file of a skill is a folder of another (`a` and `a/b`); a skill has `SKILL.md`, as Claude Code ignores a
     folder without one.
   - `harness.argv`: not empty. `checkout.commit`: 7 to 64 hex digits. `checkout.mount`: one of the spec's mounts.
   - `schema.invalid`: the output schema compiles (draft 2020-12, no formats asserted, no remote references, as
     `cicada-axum`'s check).

   A refusal's message names the item (`input "../x": …`); the rule is the fixed name. Inputs map a name to text; when
   `agent-inputs` adds references, a value that is an object (`{"ref": …}`) stays apart from a string, so the shape
   holds.

4. **`RunPolicy`**:

   ```rust
   #[async_trait]
   pub trait RunPolicy: Send + Sync {
       async fn check(&self, spec: &RunSpec, author: &Author) -> Result<Resolved, PolicyError>;
   }
   pub enum PolicyError { Refused(Refusal), Unavailable(String) }
   pub struct Refusal { pub rule: String, pub message: String } // rule: "image.unknown", "limits.time", …
   pub struct Author { pub id: String, pub groups: BTreeSet<String> }
   ```

   `Unavailable` is for a host's own policy whose store is down; it is never a refusal, and `agent-run` decides what
   the run does with it. The public types are `#[non_exhaustive]`. `rule` is a short dotted name a host can match; the ready-made rules are listed in the rustdoc and are stable.
   `Author`, `Refusal` and `Resolved` are serde types, as the run journals them.

5. **`Resolved`** holds what the run needs and nothing an author typed in a path: the image `{reference, pull}`; the
   mounts `{name, kind, source, target}` with `read_only` always true; the checkout `{target, commit}` (the mount's
   target); and the limits with every value set. The spec stays the source of the prompt, files and schema.

6. **`Catalog`**, the ready-made policy, from plain config: a serde struct (`CatalogConfig`, camelCase) that a host
   builds in Rust or reads from any format serde reads, such as TOML; `Catalog::new(config)` checks it once and fails
   with a `CatalogError` naming the entry. Not taken: a TOML reader in the crate (a host already has one; `cicada-app`
   can wire it later).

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

   Its check: the spec's own check (3); then `image.unknown`; `mount.unknown`; then the limits. A limit the spec sets
   is refused when it is over the author's maximum or under the floor (`limits.time`, `limits.cpu`, `limits.memory`,
   `limits.output`). The floor exists because Docker reads 0 as no limit (review B1): time and output above 0,
   `cpuMillis` at least 10, `memoryBytes` at least 6 MiB. An author's maximum per limit is the largest of their
   groups' that set it, else the catalog's; an unset limit takes the lower of the default and that maximum, so a
   group can lower it (review B4). A group with a lower maximum lowers it for its members on purpose: put guests in
   no other group that sets the limit.

   `Catalog::new` refuses, naming the entry: a default or maximum under the floor, a default over the catalog's
   maximum, a mount target that is not absolute and normalised (no `.`, `..`, `//` or trailing `/`), that is `/`, or
   that is, holds or lies in `/in`, `/out`, `/work`, `/tmp` (where the runner keeps Claude Code's config) or another
   mount's target. `CatalogConfig` refuses unknown fields too; an image's `pull` defaults to `ifMissing`.

   Images and mounts are open to every author (review Q1, decided in the loop): a host that keeps one for a group
   wraps `Catalog` in its own `RunPolicy`; the trifecta rule of `sandbox-door-egress` covers private data.

## Breakage

- Nothing breaks: a new crate. The builder adds it where the checks list every crate (`scripts/ci/dependency-trees.sh`,
  the resolver's `PACKAGES` in `skills/cicada/scripts/cicada_source.py` if the skill tests ask).
- Handoff: the first section of a new guide for the crate (the spec, the catalog, a refusal; not `docs/agents.md`,
  which routes consumers' agents), the `AGENTS.md` map row, the crate lists of the README and `skills/cicada/SKILL.md`.
  No doc block breaks.

## Design review

Round 1 (`agent-spec.design.1`, not yet): B1 the floor of each limit; B2 the whole JSON capped, NUL and depth; B3 no
`cicada-containers` yet, own enums; B4 an unset limit takes the lower; B5 the runner's names refused; B6 the rules
listed, with scenarios. Round 2 (`agent-spec.design.2`, not yet): the new rules got scenarios; notes taken: a group
that lowers a limit, `/tmp`, `SKILL.md`, the config's unknown fields and `pull`. Round 1 notes taken: `Unavailable` left to `agent-run`, `#[non_exhaustive]`, normalised mount targets,
the crate lists, the first refusal in order, an input shape that can grow. Q1 decided in the loop: no access per group.
