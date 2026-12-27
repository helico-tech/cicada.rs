//! The host's policy: [`RunPolicy`] checks a spec for its [`Author`] and answers [`Resolved`], or a [`PolicyError`].

use std::collections::BTreeSet;
use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::egress::{Marks, ResolvedEgress};
use crate::llm::ResolvedLlm;
use crate::mcp::ResolvedServer;
use crate::spec::RunSpec;

/// The host's policy for runs: checks a spec for its author and resolves its catalog names into what the run needs.
/// The ready-made one is [`Catalog`](crate::Catalog); a host may wrap it, or write its own.
#[async_trait]
pub trait RunPolicy: Send + Sync {
    /// The spec resolved for `author`; a [`PolicyError::Refused`] that names the rule it breaks, or
    /// [`PolicyError::Unavailable`] when the policy cannot answer now.
    async fn check(&self, spec: &RunSpec, author: &Author) -> Result<Resolved, PolicyError>;
}

/// Why a [`RunPolicy`] gives no [`Resolved`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PolicyError {
    /// The spec breaks a rule; the author can fix it.
    Refused(Refusal),
    /// The policy cannot answer now, such as a host's policy whose store is down; never a refusal.
    Unavailable(String),
}

impl fmt::Display for PolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PolicyError::Refused(refusal) => write!(f, "refused: {refusal}"),
            PolicyError::Unavailable(why) => write!(f, "the policy is unavailable: {why}"),
        }
    }
}

impl std::error::Error for PolicyError {}

impl From<Refusal> for PolicyError {
    fn from(refusal: Refusal) -> Self {
        PolicyError::Refused(refusal)
    }
}

/// A spec's refusal: the rule it breaks, a short dotted name a host can match, and a message that names the item.
///
/// The ready-made rules, stable, in the order the checks run. The spec's own check ([`RunSpec::check`]):
///
/// | Rule | Refuses |
/// | --- | --- |
/// | `spec.size` | a spec whose JSON is over 256 KiB, all of it |
/// | `spec.text` | a NUL character in any string or key |
/// | `spec.depth` | more than 32 arrays and objects inside each other |
/// | `input.name` | an input name that is not 1 to 100 letters, digits, `.`, `_` or `-`, starting with a letter or digit |
/// | `input.reserved` | an input named `run.json`, `instructions` or `skills`, the runner's own in `/in` |
/// | `input.count` | more than 16 stored inputs |
/// | `input.name` | a stored input's name that is not such a name, or that is also one of the spec's inputs |
/// | `input.reserved` | a stored input with one of the runner's names |
/// | `input.outputs` | a stored input whose `outputs` is not a container name |
/// | `input.path` | a stored input whose path is not 1 to 8 such names joined by `/` |
/// | `instruction.name` | an instruction name that is not such a name, or does not end in `.md` |
/// | `skill.name` | a skill name that is not such a name |
/// | `skill.path` | a skill file whose path is not 1 to 4 such names joined by `/`, a file that is a folder of another (`a` and `a/b`), or a skill without `SKILL.md` |
/// | `harness.argv` | a command with an empty `argv` |
/// | `checkout.commit` | a commit that is not 7 to 64 hex digits |
/// | `checkout.mount` | a checkout on a mount the spec does not list |
/// | `egress.name` | an egress profile name that is not such a name |
/// | `tool.name` | a tool that is not `<server>/<tool>`, the server 1 to 32 lowercase letters, digits and `-`, the tool 1 to 64 letters, digits, `_` and `-` |
/// | `tool.harness` | a `command` spec with tools: only a `claudeCode` run's door serves tools |
/// | `changes.checkout` | a spec that asks for changes without a checkout |
/// | `schema.invalid` | an output schema that does not compile (draft 2020-12) |
///
/// Then the [`Catalog`](crate::Catalog)'s:
///
/// | Rule | Refuses |
/// | --- | --- |
/// | `image.unknown` | an image the catalog does not list |
/// | `mount.unknown` | a mount the catalog does not list |
/// | `egress.unknown` | an egress profile the catalog does not list |
/// | `tool.unknown` | a tool whose server the catalog does not list, or that its server does not list; an app tool (`app/<tool>`) of a catalog without an app section, or that the section does not list |
/// | `limits.time` | a time over the author's maximum, or zero |
/// | `limits.cpu` | `cpuMillis` over the author's maximum, or under 10 |
/// | `limits.memory` | `memoryBytes` over the author's maximum, or under 6 MiB |
/// | `limits.output` | `outputBytes` over the author's maximum, or zero |
/// | `limits.input` | `inputBytes` over the author's maximum |
/// | `llm.model` | a `claudeCode` spec's model, or one of its `models`, that the catalog's LLM section does not price |
/// | `llm.serverTool` | a `claudeCode` spec's server tool that the catalog's LLM section does not name |
/// | `llm.budget` | a `claudeCode` spec's budget of 0, over the LLM budget's `max`, or over its `default` without a `max` |
/// | `trifecta` | a spec whose mounts, egress profile, tools and server tools bring private data, untrusted content and a way out together, for every author and harness, once every part is looked up ([`Marks::check`](crate::Marks::check)) |
///
/// Then the run's own, in its `check` step, whatever the policy. Before the policy, for each stored input
/// ([`RunSpec::stored_inputs`](crate::RunSpec::stored_inputs)):
///
/// | Rule | Refuses |
/// | --- | --- |
/// | `input.outputs` | a key that does not start with the runs' prefix, or whose listing has no `/cicada/run.json` of at most 64 KiB that parses with `format` 1: not the outputs of an agent run of 0.37.0 or later |
/// | `input.missing` | a path the key's listing does not have under `/out` |
///
/// After the policy:
///
/// | Rule | Refuses |
/// | --- | --- |
/// | `llm.missing` | a `claudeCode` spec that the policy answered without an LLM section ([`Resolved::llm`]); a `command` spec with an egress profile gets `egress.door` instead |
/// | `llm.invalid` | a `claudeCode` spec, or a `command` spec with an egress profile, whose LLM section fails [`ResolvedLlm::check`], or whose door's settings alone ([`ResolvedLlm::door_only`]) are bad, with the cause |
/// | `egress.invalid` | a `claudeCode` or `command` spec whose egress profile ([`Resolved::egress`]) has a host the door refuses, or the LLM upstream's host on any port, with the cause |
/// | `egress.door` | a `command` spec with an egress profile that the policy answered without its door's settings ([`Resolved::llm`]); the catalog answers so without a door section |
/// | `tool.invalid` | a resolved MCP server ([`Resolved::tools`]) that the catalog's rules refuse, the reserved name `app` included, or app tools ([`Resolved::app`]) that the app section's rules refuse, with the cause |
/// | `input.size` | stored inputs whose sizes in their listings add up to more than the run's `inputBytes` |
/// | `trifecta` | a run whose marks, with the `private` and `untrusted` marks its stored inputs bring from the runs that made them, are all three ([`Marks::check`](crate::Marks::check)) |
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Refusal {
    /// The rule, such as `image.unknown`.
    pub rule: String,
    /// What breaks it, naming the item.
    pub message: String,
}

impl Refusal {
    /// A refusal by `rule`, saying `message`.
    pub fn new(rule: impl Into<String>, message: impl Into<String>) -> Self {
        Refusal { rule: rule.into(), message: message.into() }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.rule, self.message)
    }
}

impl std::error::Error for Refusal {}

/// Who asks for a run, as the host knows them: an id and the groups the policy reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Author {
    /// The host's id of the author.
    pub id: String,
    /// The author's groups.
    #[serde(default)]
    pub groups: BTreeSet<String>,
}

impl Author {
    /// The author `id` in `groups`.
    pub fn new(id: impl Into<String>, groups: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Author { id: id.into(), groups: groups.into_iter().map(Into::into).collect() }
    }
}

/// A spec resolved by the policy: what the run needs, and nothing an author typed in a path. The spec stays the
/// source of the prompt, the files and the output schema.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Resolved {
    /// The image.
    pub image: ResolvedImage,
    /// The mounts, in the spec's order; each read-only.
    #[serde(default)]
    pub mounts: Vec<ResolvedMount>,
    /// The checkout, at its mount's target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout: Option<ResolvedCheckout>,
    /// The limits, every one set.
    pub limits: Limits,
    /// The LLM of a `claudeCode` spec, which its run's door gives it: required for one, as the run refuses it without
    /// (`llm.missing`) and checks it again (`llm.invalid`). A `command` spec with an egress profile needs one too, for
    /// its door's image, egress network and limits only (`egress.door`, `llm.invalid`): its door has no LLM. Dropped
    /// by the run for a `command` spec without a profile. Build it with [`ResolvedLlm::new`], or for a `command` spec
    /// with [`ResolvedLlm::door_only`]. None in a run checked before 0.37.0, whose run file names the spec's model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm: Option<ResolvedLlm>,
    /// The egress profile, whose hosts the run may reach besides the LLM. None for no host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub egress: Option<ResolvedEgress>,
    /// The MCP servers whose tools the spec asks for, one per server, each with those tools, in the catalog's order.
    /// A `claudeCode` run checks them again by the catalog's rules (`tool.invalid`); a `command` run drops them,
    /// unchecked. Empty when the spec asks none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ResolvedServer>,
    /// The app's own tools the spec asks for (`app/<tool>`), as the server `app` at the URL of the node's tool route,
    /// with the route's secret, apart from [`tools`](Self::tools), where the run refuses the name `app`. A `claudeCode`
    /// run checks it again (`tool.invalid`): named `app`, `http` or `https` to any host with no user, query or
    /// fragment, a secret, and the tools by the catalog's rules; its door gets it at the run's own path. A `command`
    /// run drops it, unchecked. None when the spec asks none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<ResolvedServer>,
    /// The trifecta marks of the run's parts, which the policy found without all three. Empty from a policy that sets
    /// none, and in a run checked before 0.37.0. In the run's saved check, with the parts its stored inputs brought.
    #[serde(default, skip_serializing_if = "Marks::is_empty")]
    pub marks: Marks,
}

impl Resolved {
    /// The resolved run of `image` with `limits`, no mount, no checkout, no LLM, no egress profile, no tool, no app
    /// tool and no marks.
    pub fn new(image: ResolvedImage, limits: Limits) -> Self {
        Resolved {
            image,
            mounts: Vec::new(),
            checkout: None,
            limits,
            llm: None,
            egress: None,
            tools: Vec::new(),
            app: None,
            marks: Marks::new(),
        }
    }
}

/// The resolved image: its reference, when to pull it and the OCI runtime it runs under.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ResolvedImage {
    /// The image reference, such as `registry.example.com/agents/node@sha256:…`.
    pub reference: String,
    /// When to pull it.
    pub pull: Pull,
    /// The OCI runtime of its container, such as `runsc`; none for the daemon's default
    /// ([`ContainerSpec::runtime`](cicada_containers::ContainerSpec::runtime)). Left out of the JSON when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
}

impl ResolvedImage {
    /// The image `reference`, pulled by `pull`, under the daemon's default runtime.
    pub fn new(reference: impl Into<String>, pull: Pull) -> Self {
        ResolvedImage { reference: reference.into(), pull, runtime: None }
    }
}

/// When to pull an image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum Pull {
    /// Only when the node does not have it.
    #[default]
    IfMissing,
    /// Never: the node must have it.
    Never,
    /// Before every run.
    Always,
}

/// What a mount's source is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum MountKind {
    /// A named volume.
    Volume,
    /// A folder of the host.
    Bind,
}

/// A resolved mount.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ResolvedMount {
    /// Its name in the catalog.
    pub name: String,
    /// What its source is.
    pub kind: MountKind,
    /// The volume's name or the host's folder.
    pub source: String,
    /// Where it is in the container: an absolute path.
    pub target: String,
    /// Always true: an agent writes to no mount.
    pub read_only: bool,
}

impl ResolvedMount {
    /// The read-only mount `name` of `source` at `target`.
    pub fn new(name: impl Into<String>, kind: MountKind, source: impl Into<String>, target: impl Into<String>) -> Self {
        ResolvedMount { name: name.into(), kind, source: source.into(), target: target.into(), read_only: true }
    }
}

/// A resolved checkout: the commit, from the repository at a mount's target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ResolvedCheckout {
    /// The target of the mount that holds the repository.
    pub target: String,
    /// The commit.
    pub commit: String,
}

impl ResolvedCheckout {
    /// The checkout of `commit` from the repository at `target`.
    pub fn new(target: impl Into<String>, commit: impl Into<String>) -> Self {
        ResolvedCheckout { target: target.into(), commit: commit.into() }
    }
}

/// Limits with every one set: a resolved run's, or the default and the maximum of a catalog.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct Limits {
    /// The longest the run may take.
    #[serde(with = "cicada::time::serde_duration")]
    #[schemars(with = "String")]
    pub time: Duration,
    /// CPU in thousandths of a core.
    pub cpu_millis: u64,
    /// Memory in bytes.
    pub memory_bytes: u64,
    /// The most bytes of outputs.
    pub output_bytes: u64,
    /// The most bytes of stored inputs, all of them; 0 allows none. 16 MiB when left out, as in a run checked before
    /// 0.37.0.
    #[serde(default = "default_input_bytes")]
    pub input_bytes: u64,
}

/// The default of [`Limits::input_bytes`]: 16 MiB.
pub(crate) const DEFAULT_INPUT_BYTES: u64 = 16 * 1024 * 1024;

fn default_input_bytes() -> u64 {
    DEFAULT_INPUT_BYTES
}

impl Limits {
    /// The limits of `time`, `cpu_millis`, `memory_bytes` and `output_bytes`, and 16 MiB of stored inputs; set
    /// [`input_bytes`](Self::input_bytes) to change it.
    pub fn new(time: Duration, cpu_millis: u64, memory_bytes: u64, output_bytes: u64) -> Self {
        Limits { time, cpu_millis, memory_bytes, output_bytes, input_bytes: DEFAULT_INPUT_BYTES }
    }
}
