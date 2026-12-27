//! [`Catalog`], the ready-made [`RunPolicy`], from plain config ([`CatalogConfig`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Bound::{Excluded, Unbounded};
use std::time::Duration;

use async_trait::async_trait;
use cicada::time::format_duration;
use serde::{Deserialize, Serialize};

use crate::egress::{EgressProfile, Mark, Marks, ResolvedEgress, upstream_host};
use crate::llm::{DoorConfig, LlmConfig, ResolvedLlm, check_server_tool_name, dollars, read_section};
use crate::mcp::{
    APP, AppToolsConfig, McpServerConfig, ResolvedServer, check_app, check_server, check_tool, split_tool,
};
use crate::policy::{
    Author, Limits, MountKind, PolicyError, Pull, Refusal, Resolved, ResolvedCheckout, ResolvedImage, ResolvedMount,
    RunPolicy,
};
use crate::spec::{HarnessSpec, PartialLimits, RunSpec, quoted};

/// The least CPU a limit may set: Docker reads 0 as no limit.
const MIN_CPU_MILLIS: u64 = 10;
/// The least memory a limit may set: Docker refuses less than 6 MiB, and reads 0 as no limit.
const MIN_MEMORY_BYTES: u64 = 6 * 1024 * 1024;
/// The runner's own folders in the container, which no mount may be, hold or lie in.
const RUNNER_FOLDERS: [&str; 4] = ["/in", "/out", "/work", "/tmp"];

/// The config of a [`Catalog`]: the images, the mounts, the egress profiles ([`EgressProfile`]), the MCP servers
/// ([`McpServerConfig`], which has its own example), the app's own tools ([`AppToolsConfig`], which has its own
/// example), the limits per group of authors, the runs' door ([`DoorConfig`], which has its own example), and the LLM
/// of Claude Code runs ([`LlmConfig`], which has its own example). camelCase, and unknown fields refused, so a host
/// builds it in Rust or reads it from any format serde reads, such as TOML:
///
/// ```
/// use cicada_agents::{Catalog, CatalogConfig};
///
/// let config: CatalogConfig = toml::from_str(r#"
///     [images.node-agent]
///     reference = "registry.example.com/agents/node@sha256:4f2a9c1e"
///     [mounts.mirror]
///     kind = "volume"
///     source = "factory-mirror"
///     target = "/mnt/mirror"
///     [mounts.docs]
///     kind = "bind"
///     source = "/srv/public-docs"
///     target = "/mnt/docs"
///     marks = []
///     [egress.registries]
///     hosts = [{ host = "registry.npmjs.org" }, { host = "*.crates.io" }]
///     [limits]
///     default = { time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }
///     max = { time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }
///     [groups.admins.max]
///     time = "PT8H"
/// "#)?;
/// let catalog = Catalog::new(config)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct CatalogConfig {
    /// The images by the name a spec gives.
    #[serde(default)]
    pub images: BTreeMap<String, ImageConfig>,
    /// The mounts by the name a spec gives.
    #[serde(default)]
    pub mounts: BTreeMap<String, MountConfig>,
    /// The egress profiles by the name a spec gives.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub egress: BTreeMap<String, EgressProfile>,
    /// The MCP servers by name, whose tools a spec asks for as `<server>/<tool>`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mcp: BTreeMap<String, McpServerConfig>,
    /// The app's own tools, which a spec asks for as `app/<tool>`; without it, a spec that asks for one is refused
    /// (`tool.unknown`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AppToolsConfig>,
    /// The default and the maximum of every limit.
    pub limits: LimitsConfig,
    /// The groups of authors by name, each with its own maxima.
    #[serde(default)]
    pub groups: BTreeMap<String, GroupConfig>,
    /// The door of the runs that have one: every `claudeCode` run, and each `command` run with an egress profile, which
    /// is refused without it (`egress.door`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub door: Option<DoorConfig>,
    /// The LLM of `claudeCode` specs, which are refused without it (`llm.missing`). It needs a `door`.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "read_section")]
    pub llm: Option<LlmConfig>,
}

impl CatalogConfig {
    /// A config with `limits` and no image, mount, egress profile, MCP server, app tools, group, door or LLM; add them
    /// to its maps, and set its `app`, `door` and `llm`.
    pub fn new(limits: LimitsConfig) -> Self {
        CatalogConfig {
            images: BTreeMap::new(),
            mounts: BTreeMap::new(),
            egress: BTreeMap::new(),
            mcp: BTreeMap::new(),
            app: None,
            limits,
            groups: BTreeMap::new(),
            door: None,
            llm: None,
        }
    }
}

/// An image of the catalog.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct ImageConfig {
    /// The image reference, best with its digest.
    pub reference: String,
    /// When to pull it; `ifMissing` when not given.
    #[serde(default)]
    pub pull: Pull,
    /// The OCI runtime its runs' containers run under, such as gVisor's `runsc`, which the Docker daemon must have;
    /// the daemon's default when not given. Checked for its form when the catalog is built
    /// ([`check_runtime_name`](cicada_containers::check_runtime_name)). The daemon's `runsc` must run with
    /// `--overlay2=none`, or the run's `/out` is empty on the host's side
    /// ([`ContainerSpec::runtime`](cicada_containers::ContainerSpec::runtime)). Only the host names it: a spec cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
}

impl ImageConfig {
    /// The image `reference`, pulled when missing, under the daemon's default runtime.
    pub fn new(reference: impl Into<String>) -> Self {
        ImageConfig { reference: reference.into(), pull: Pull::default(), runtime: None }
    }
}

/// A mount of the catalog, always read-only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct MountConfig {
    /// What its source is.
    pub kind: MountKind,
    /// The volume's name or the host's folder.
    pub source: String,
    /// Where it is in the container: an absolute, normalised path outside the runner's folders and other mounts.
    pub target: String,
    /// Its trifecta marks: [`Mark::Private`] by default, as a host's mount holds the host's data. `[]` for a mount of
    /// public data, `["untrusted"]` for one of content from others.
    #[serde(default = "private", skip_serializing_if = "is_private")]
    pub marks: BTreeSet<Mark>,
}

impl MountConfig {
    /// The mount of `source` at `target`, marked [`Mark::Private`].
    pub fn new(kind: MountKind, source: impl Into<String>, target: impl Into<String>) -> Self {
        MountConfig { kind, source: source.into(), target: target.into(), marks: private() }
    }
}

/// A mount's default marks.
fn private() -> BTreeSet<Mark> {
    [Mark::Private].into()
}

fn is_private(marks: &BTreeSet<Mark>) -> bool {
    *marks == private()
}

/// The catalog's default and maximum of every limit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct LimitsConfig {
    /// What a run gets for a limit its spec does not set, unless the author's maximum is lower.
    pub default: Limits,
    /// The most a spec may ask for, for an author whose groups set no maximum of their own.
    pub max: Limits,
}

impl LimitsConfig {
    /// The limits `default` and `max`.
    pub fn new(default: Limits, max: Limits) -> Self {
        LimitsConfig { default, max }
    }
}

/// A group of authors: its own maxima, which replace the catalog's for its members.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct GroupConfig {
    /// The maxima the group sets; one it does not set stays the catalog's.
    #[serde(default)]
    pub max: PartialLimits,
}

impl GroupConfig {
    /// A group with the maxima `max`.
    pub fn new(max: PartialLimits) -> Self {
        GroupConfig { max }
    }
}

/// Why [`Catalog::new`] refuses a config: the entry, such as `mounts.mirror` or `limits.default`, and what is wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CatalogError {
    /// The entry of the config.
    pub entry: String,
    /// What is wrong with it.
    pub message: String,
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "catalog entry {}: {}", self.entry, self.message)
    }
}

impl std::error::Error for CatalogError {}

/// The ready-made [`RunPolicy`]: images, mounts and egress profiles by name, open to every author, and limits per
/// group of authors.
///
/// Its check runs the spec's own ([`RunSpec::check`]), then `image.unknown`, `mount.unknown`, `egress.unknown`,
/// `tool.unknown`, the limits, `llm.model`, `llm.serverTool`, `llm.budget` and `trifecta`. A limit the spec sets is
/// refused over the author's maximum, or under its floor, as Docker reads 0 as no limit: time and output above 0,
/// `cpuMillis` at least 10, `memoryBytes` at least 6 MiB (`limits.time`, `limits.cpu`, `limits.memory`,
/// `limits.output`); `inputBytes`, the most bytes of the spec's stored inputs, may be 0, which refuses any stored input
/// (`limits.input`), and is 16 MiB in the default and the maximum when the config leaves it out. An author's maximum
/// per limit is the largest of their groups' that set it, else the catalog's; a limit the spec does not set takes the
/// lower of the default and that maximum. So a group with a lower maximum lowers it for its members: put guests in no
/// other group that sets the limit. A host that keeps an image, a mount, an egress profile or a tool for some authors
/// wraps the catalog in its own policy.
///
/// The trifecta rule refuses a spec whose mounts, egress profile, tools and server tools together bring private data,
/// untrusted content and a way out, by their marks ([`MountConfig::marks`], [`EgressProfile::marks`],
/// [`McpToolConfig::marks`](crate::McpToolConfig::marks), [`ServerToolConfig::marks`](crate::ServerToolConfig::marks)),
/// for every author and harness (`trifecta`), once every part is looked up; [`Resolved::marks`] names the parts that
/// brought each mark, [`Resolved::egress`] holds the profile's hosts, and [`Resolved::tools`] the spec's tools under
/// their servers, but for the app's tools (`app/<tool>`), which it resolves from its app section into
/// [`Resolved::app`]. A tool given twice is used once.
///
/// It gives its door and LLM sections to a `claudeCode` spec ([`Resolved::llm`]), and to a `command` spec with an
/// egress profile, for its door's settings: resolved as for a `claudeCode` spec that names no model or budget, or its
/// door section alone when it has no LLM section ([`ResolvedLlm::door_only`]). A `command` spec without a profile gets
/// none. A `claudeCode` spec's section has the spec's model, or the section's `defaultModel` when the spec names none;
/// a model the section does not price is refused (`llm.model`), and so is a server tool it does not name
/// (`llm.serverTool`). The run's budget is the spec's, or the section's `default` when it asks none; a budget of 0,
/// over the section's `max`, or over its `default` when it has no `max`, is refused (`llm.budget`). One cap for every
/// author: a host that wants one per group wraps the catalog in its own policy. Without an LLM section it answers a
/// `claudeCode` spec without one, and looks up neither its model nor its `serverTools`: the run refuses it
/// (`llm.missing`). Without a door section it answers a `command` spec with a profile without one, and the run refuses
/// that too (`egress.door`).
#[derive(Clone, Debug)]
pub struct Catalog {
    config: CatalogConfig,
}

impl Catalog {
    /// The catalog of `config`, checked once. It refuses an image's malformed runtime, a default or maximum under the
    /// floor, a default over the catalog's maximum, a mount target that is not absolute and normalised (no `.`, `..`,
    /// `//` or trailing `/`), that is `/`, or that is, holds or lies in `/in`, `/out`, `/work`, `/tmp` or another
    /// mount's target; a door section with an empty image reference, a malformed runtime or network name, or limits
    /// under their floors (`door`); an LLM section without a door section (`door`), with a `defaultModel` it does not
    /// price, a budget `max` under its `default` (`llm.budget`), that [`ResolvedLlm::check`] refuses for its
    /// `defaultModel`, so a catalog that loads gives doors that start, or with a server tool's key that is not
    /// lowercase letters, digits and `_`, or that is the start of another (`llm.serverTools.<key>`); and an egress
    /// profile without hosts, with a host the door refuses
    /// ([`EgressHost::check`](cicada_sandbox::door::EgressHost::check)), or, with an LLM section, with the LLM
    /// upstream's host on any port: the agent would reach the LLM around its door and its budget. It refuses an MCP
    /// server whose name is not 1 to 32 lowercase letters, digits and `-` or is `app`, whose URL the door would refuse
    /// ([`upstream_base`](cicada_sandbox::door::upstream_base)), whose secret's name is not one, or that has no tool,
    /// and a tool whose name is not 1 to 64 letters, digits, `_` and `-`, or whose name in Claude Code,
    /// `mcp__door__<server>__<tool>`, is over 64 characters (`mcp.<server>`, `mcp.<server>.tools.<tool>`); a tool
    /// without marks fails to parse. It refuses an app section whose URL is not `http` or `https`, or has no host, a
    /// user, a query or a fragment, whose secret's name is not one, or that has no tool, and a tool of it by the rules
    /// of a server's (`app`, `app.tools.<tool>`); an app section without a secret or tools fails to parse.
    pub fn new(config: CatalogConfig) -> Result<Self, CatalogError> {
        for (name, image) in &config.images {
            if let Some(runtime) = &image.runtime {
                cicada_containers::check_runtime_name(runtime)
                    .map_err(|error| CatalogError { entry: format!("images.{name}"), message: error.message })?;
            }
        }
        let limits = &config.limits;
        floors("limits.default", &partial(&limits.default))?;
        floors("limits.max", &partial(&limits.max))?;
        over_max(&limits.default, &limits.max)?;
        for (name, group) in &config.groups {
            floors(&format!("groups.{name}.max"), &group.max)?;
        }
        for (name, mount) in &config.mounts {
            let error = |message: String| CatalogError { entry: format!("mounts.{name}"), message };
            let target = mount.target.as_str();
            if !normalised(target) {
                return Err(error(format!("target {}: not an absolute, normalised path", quoted(target))));
            }
            if target == "/" {
                return Err(error("target \"/\": the whole container".into()));
            }
            if let Some(folder) = RUNNER_FOLDERS.iter().find(|folder| overlap(target, folder)) {
                return Err(error(format!("target {}: is, holds or lies in the runner's {folder}", quoted(target))));
            }
            let other = config.mounts.iter().find(|(other, m)| *other != name && overlap(target, &m.target));
            if let Some((other, _)) = other {
                return Err(error(format!(
                    "target {}: is, holds or lies in mount {}'s",
                    quoted(target),
                    quoted(other)
                )));
            }
        }
        if let Some(door) = &config.door {
            ResolvedLlm::door_only(door)
                .map_err(|error| CatalogError { entry: "door".into(), message: error.message })?;
        }
        if let Some(llm) = &config.llm {
            let Some(door) = &config.door else {
                let message =
                    "missing: the LLM section needs it, for the image and the egressNetwork of its runs' doors";
                return Err(CatalogError { entry: "door".into(), message: message.into() });
            };
            if !llm.models.is_empty() && !llm.models.contains_key(&llm.default_model) {
                let message = format!("defaultModel {}: not one of its models", quoted(&llm.default_model));
                return Err(CatalogError { entry: "llm.defaultModel".into(), message });
            }
            if let Some(max) = llm.budget.max
                && max < llm.budget.default
            {
                let message = format!("max {}: under its default, {}", dollars(max), dollars(llm.budget.default));
                return Err(CatalogError { entry: "llm.budget".into(), message });
            }
            ResolvedLlm::new(door, llm, &llm.default_model, None)
                .map_err(|error| CatalogError { entry: "llm".into(), message: error.message })?;
            for name in llm.server_tools.keys() {
                let error = |message: String| CatalogError { entry: format!("llm.serverTools.{name}"), message };
                check_server_tool_name(name).map_err(error)?;
                // In the sorted map, the keys that start with this one come right after it.
                let next = llm.server_tools.range::<String, _>((Excluded(name), Unbounded)).next();
                if let Some((longer, _)) = next.filter(|(longer, _)| longer.starts_with(name.as_str())) {
                    let why = "which the door would let through under its marks";
                    return Err(error(format!("{}: the start of {}, {why}", quoted(name), quoted(longer))));
                }
            }
        }
        let upstream = config.llm.as_ref().and_then(|llm| upstream_host(&llm.upstream));
        for (name, profile) in &config.egress {
            let error = |message: String| CatalogError { entry: format!("egress.{name}"), message };
            if profile.hosts.is_empty() {
                return Err(error("it lists no host".into()));
            }
            for entry in &profile.hosts {
                entry.check(upstream.as_deref()).map_err(error)?;
            }
        }
        for (name, server) in &config.mcp {
            let entry = format!("mcp.{name}");
            check_server(name, &server.url, server.secret.as_deref())
                .map_err(|message| CatalogError { entry: entry.clone(), message })?;
            if server.tools.is_empty() {
                return Err(CatalogError { entry, message: "it lists no tool".into() });
            }
            for tool in server.tools.keys() {
                check_tool(name, tool)
                    .map_err(|message| CatalogError { entry: format!("{entry}.tools.{tool}"), message })?;
            }
        }
        if let Some(app) = &config.app {
            let error = |message: String| CatalogError { entry: APP.into(), message };
            check_app(&app.url, &app.secret).map_err(error)?;
            if app.tools.is_empty() {
                return Err(error("it lists no tool".into()));
            }
            for tool in app.tools.keys() {
                check_tool(APP, tool)
                    .map_err(|message| CatalogError { entry: format!("{APP}.tools.{tool}"), message })?;
            }
        }
        Ok(Catalog { config })
    }

    /// The config, as checked.
    pub fn config(&self) -> &CatalogConfig {
        &self.config
    }

    /// `spec` resolved for `author`, or the first rule it breaks.
    pub fn resolve(&self, spec: &RunSpec, author: &Author) -> Result<Resolved, Refusal> {
        spec.check()?;
        let image = self.config.images.get(&spec.image).ok_or_else(|| {
            Refusal::new("image.unknown", format!("image {}: not in the catalog", quoted(&spec.image)))
        })?;
        let mut mounts: Vec<ResolvedMount> = Vec::new();
        for name in &spec.mounts {
            let mount =
                self.config.mounts.get(name).ok_or_else(|| {
                    Refusal::new("mount.unknown", format!("mount {}: not in the catalog", quoted(name)))
                })?;
            if !mounts.iter().any(|m| &m.name == name) {
                mounts.push(ResolvedMount::new(name, mount.kind, &mount.source, &mount.target));
            }
        }
        let egress = match &spec.egress {
            Some(name) => {
                let profile = self.config.egress.get(name).ok_or_else(|| {
                    Refusal::new("egress.unknown", format!("egress profile {}: not in the catalog", quoted(name)))
                })?;
                Some((name, profile))
            }
            None => None,
        };
        // The spec's tools by server, in the catalog's order, and each once in the spec's order for its marks; the
        // app's apart.
        let mut servers: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let mut app_tools: BTreeSet<&str> = BTreeSet::new();
        let mut tools = Vec::new();
        for tool in &spec.tools {
            let (server, name) = split_tool(tool).expect("the spec's own check passed");
            if server == APP {
                let app = self.config.app.as_ref().ok_or_else(|| {
                    let message = format!("tool {}: the catalog has no app section", quoted(tool));
                    Refusal::new("tool.unknown", message)
                })?;
                let marked = app.tools.get(name).ok_or_else(|| {
                    let message = format!("tool {}: not one of the app's tools", quoted(tool));
                    Refusal::new("tool.unknown", message)
                })?;
                if app_tools.insert(name) {
                    tools.push((tool, marked));
                }
                continue;
            }
            let config = self.config.mcp.get(server).ok_or_else(|| {
                let message = format!("tool {}: server {} is not in the catalog", quoted(tool), quoted(server));
                Refusal::new("tool.unknown", message)
            })?;
            let marked = config.tools.get(name).ok_or_else(|| {
                let message = format!("tool {}: not one of server {}'s tools", quoted(tool), quoted(server));
                Refusal::new("tool.unknown", message)
            })?;
            if servers.entry(server).or_default().insert(name) {
                tools.push((tool, marked));
            }
        }
        let checkout = spec
            .checkout
            .as_ref()
            .map(|checkout| ResolvedCheckout::new(&self.config.mounts[&checkout.mount].target, &checkout.commit));
        let limits = self.limits(&spec.limits, &author.groups)?;
        let mut marks = Marks::new();
        for mount in &mounts {
            for mark in &self.config.mounts[&mount.name].marks {
                marks.add(*mark, format!("mount {}", mount.name));
            }
        }
        if let Some((name, profile)) = egress {
            for mark in profile.counted_marks() {
                marks.add(mark, format!("egress {name}"));
            }
        }
        for (tool, config) in tools {
            for mark in &config.marks {
                marks.add(*mark, format!("tool {tool}"));
            }
        }
        let mut resolved_image = ResolvedImage::new(&image.reference, image.pull);
        resolved_image.runtime.clone_from(&image.runtime);
        // A catalog with an LLM section has a door section.
        let llm = match (&spec.harness, &self.config.door, &self.config.llm) {
            (HarnessSpec::ClaudeCode { model, budget, server_tools, models, .. }, Some(door), Some(config)) => {
                let model = model.as_deref().unwrap_or(&config.default_model);
                for model in std::iter::once(model).chain(models.iter().map(String::as_str)) {
                    if !config.models.contains_key(model) {
                        let message = format!("model {}: not one of the catalog's models", quoted(model));
                        return Err(Refusal::new("llm.model", message));
                    }
                }
                for name in server_tools {
                    let Some(tool) = config.server_tools.get(name) else {
                        let message = format!("server tool {}: not one of the catalog's", quoted(name));
                        return Err(Refusal::new("llm.serverTool", message));
                    };
                    for mark in tool.counted_marks() {
                        marks.add(mark, format!("serverTool {name}"));
                    }
                }
                config.budget.of(*budget).map_err(|why| Refusal::new("llm.budget", why))?;
                let llm = ResolvedLlm::new(door, config, model, *budget)
                    .and_then(|llm| llm.models(config, models))
                    .and_then(|llm| llm.server_tools(config, server_tools));
                Some(llm.map_err(|error| Refusal::new("llm.invalid", error.message))?)
            }
            // A command run with a profile gets a door without the LLM, whose upstream its profile may still not name.
            (HarnessSpec::Command { .. }, Some(door), config) if spec.egress.is_some() => {
                let llm = match config {
                    Some(config) => ResolvedLlm::new(door, config, &config.default_model, None),
                    None => ResolvedLlm::door_only(door),
                };
                Some(llm.map_err(|error| Refusal::new("llm.invalid", error.message))?)
            }
            _ => None,
        };
        // Last, so that every part is looked up before the marks are judged.
        marks.check()?;
        let egress = egress.map(|(name, profile)| ResolvedEgress::new(name, profile.hosts.iter().cloned()));
        let tools = servers
            .into_iter()
            .map(|(name, tools)| {
                let config = &self.config.mcp[name];
                let mut server = ResolvedServer::new(name, &config.url, tools);
                server.secret.clone_from(&config.secret);
                server
            })
            .collect();
        let app = self.config.app.as_ref().filter(|_| !app_tools.is_empty()).map(|config| {
            let mut app = ResolvedServer::new(APP, &config.url, app_tools);
            app.secret = Some(config.secret.clone());
            app
        });
        Ok(Resolved { image: resolved_image, mounts, checkout, limits, llm, egress, tools, app, marks })
    }

    /// The limits for an author in `groups` who asks for `asked`.
    fn limits(&self, asked: &PartialLimits, groups: &BTreeSet<String>) -> Result<Limits, Refusal> {
        let (default, max) = (&self.config.limits.default, &self.config.limits.max);
        let groups: Vec<&PartialLimits> =
            groups.iter().filter_map(|name| self.config.groups.get(name)).map(|group| &group.max).collect();
        let max_of = |of: fn(&PartialLimits) -> Option<u64>, catalog: u64| {
            groups.iter().filter_map(|group| of(group)).max().unwrap_or(catalog)
        };
        let time_max = groups.iter().filter_map(|group| group.time).max().unwrap_or(max.time);
        let time = pick(asked.time, default.time, time_max, Duration::from_nanos(1)).map_err(|bound| {
            let text = |d: Duration| format_duration(d);
            refusal("limits.time", "time", bound.map(text), &text(asked.time.unwrap_or_default()), "above zero")
        })?;
        let number = |rule: &str, field: &str, of: fn(&PartialLimits) -> Option<u64>, default: u64, max: u64, floor| {
            let asked = of(asked);
            pick(asked, default, max_of(of, max), floor).map_err(|bound| {
                let least = if floor == 1 { "above zero".to_string() } else { floor.to_string() };
                refusal(rule, field, bound.map(|m| m.to_string()), &asked.unwrap_or_default().to_string(), &least)
            })
        };
        Ok(Limits {
            time,
            cpu_millis: number(
                "limits.cpu",
                "cpuMillis",
                |l| l.cpu_millis,
                default.cpu_millis,
                max.cpu_millis,
                MIN_CPU_MILLIS,
            )?,
            memory_bytes: number(
                "limits.memory",
                "memoryBytes",
                |l| l.memory_bytes,
                default.memory_bytes,
                max.memory_bytes,
                MIN_MEMORY_BYTES,
            )?,
            output_bytes: number(
                "limits.output",
                "outputBytes",
                |l| l.output_bytes,
                default.output_bytes,
                max.output_bytes,
                1,
            )?,
            // 0 is allowed: it refuses any stored input.
            input_bytes: number(
                "limits.input",
                "inputBytes",
                |l| l.input_bytes,
                default.input_bytes,
                max.input_bytes,
                0,
            )?,
        })
    }
}

/// The bound a limit a spec asks for passes.
enum Bound<T> {
    /// Under its floor.
    Under,
    /// Over the author's maximum, this one.
    Over(T),
}

impl<T> Bound<T> {
    fn map<U>(self, f: impl FnOnce(T) -> U) -> Bound<U> {
        match self {
            Bound::Under => Bound::Under,
            Bound::Over(max) => Bound::Over(f(max)),
        }
    }
}

/// The refusal by `rule` of `field` set to `value`, which passes `bound`; `least` is the text of its floor.
fn refusal(rule: &str, field: &str, bound: Bound<String>, value: &str, least: &str) -> Refusal {
    let why = match bound {
        Bound::Under => format!("under the least, {least}"),
        Bound::Over(max) => format!("over the author's maximum, {max}"),
    };
    Refusal::new(rule, format!("{field} {value}: {why}"))
}

#[async_trait]
impl RunPolicy for Catalog {
    async fn check(&self, spec: &RunSpec, author: &Author) -> Result<Resolved, PolicyError> {
        Ok(self.resolve(spec, author)?)
    }
}

/// The value of one limit: the asked one within `floor..=max`, else the bound it passes; unset, the lower of `default`
/// and `max`.
fn pick<T: Ord + Copy>(asked: Option<T>, default: T, max: T, floor: T) -> Result<T, Bound<T>> {
    match asked {
        None => Ok(default.min(max)),
        Some(value) if value < floor => Err(Bound::Under),
        Some(value) if value > max => Err(Bound::Over(max)),
        Some(value) => Ok(value),
    }
}

/// `limits` as partial limits, each set.
fn partial(limits: &Limits) -> PartialLimits {
    PartialLimits {
        time: Some(limits.time),
        cpu_millis: Some(limits.cpu_millis),
        memory_bytes: Some(limits.memory_bytes),
        output_bytes: Some(limits.output_bytes),
        input_bytes: Some(limits.input_bytes),
    }
}

/// Refuses `entry` when a limit it sets is under its floor.
fn floors(entry: &str, limits: &PartialLimits) -> Result<(), CatalogError> {
    let error = |message: String| Err(CatalogError { entry: entry.into(), message });
    if limits.time == Some(Duration::ZERO) {
        return error("time PT0S: under the least, above zero".into());
    }
    if let Some(cpu) = limits.cpu_millis.filter(|cpu| *cpu < MIN_CPU_MILLIS) {
        return error(format!("cpuMillis {cpu}: under the least, {MIN_CPU_MILLIS}"));
    }
    if let Some(memory) = limits.memory_bytes.filter(|memory| *memory < MIN_MEMORY_BYTES) {
        return error(format!("memoryBytes {memory}: under the least, {MIN_MEMORY_BYTES}"));
    }
    if limits.output_bytes == Some(0) {
        return error("outputBytes 0: under the least, above zero".into());
    }
    Ok(())
}

/// Refuses a catalog's default over its maximum.
fn over_max(default: &Limits, max: &Limits) -> Result<(), CatalogError> {
    let over = if default.time > max.time {
        Some(format!("time {} over the maximum {}", format_duration(default.time), format_duration(max.time)))
    } else if default.cpu_millis > max.cpu_millis {
        Some(format!("cpuMillis {} over the maximum {}", default.cpu_millis, max.cpu_millis))
    } else if default.memory_bytes > max.memory_bytes {
        Some(format!("memoryBytes {} over the maximum {}", default.memory_bytes, max.memory_bytes))
    } else if default.output_bytes > max.output_bytes {
        Some(format!("outputBytes {} over the maximum {}", default.output_bytes, max.output_bytes))
    } else if default.input_bytes > max.input_bytes {
        Some(format!("inputBytes {} over the maximum {}", default.input_bytes, max.input_bytes))
    } else {
        None
    };
    match over {
        Some(message) => Err(CatalogError { entry: "limits.default".into(), message }),
        None => Ok(()),
    }
}

/// Whether `path` is absolute and normalised: `/`, or `/` and names with no `.`, `..` or empty one.
fn normalised(path: &str) -> bool {
    path == "/"
        || path.strip_prefix('/').is_some_and(|rest| rest.split('/').all(|part| !matches!(part, "" | "." | "..")))
}

/// Whether one of two normalised paths is, holds or lies in the other.
fn overlap(a: &str, b: &str) -> bool {
    let within = |inner: &str, outer: &str| inner.strip_prefix(outer).is_some_and(|rest| rest.starts_with('/'));
    a == b || within(a, b) || within(b, a)
}
