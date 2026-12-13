//! A run's tools from MCP servers (ADR 0097, parts 1, 2 and 7): the catalog's servers ([`McpServerConfig`]), each
//! with its tools and their marks ([`McpToolConfig`]), and what a run gets of them ([`ResolvedServer`]).

use std::collections::{BTreeMap, BTreeSet};

use cicada_sandbox::door::upstream_base;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::egress::Mark;
use crate::secret::check_secret_name;
use crate::spec::quoted;

/// The server name kept for the app's own tools.
const APP: &str = "app";
/// The most characters of a server's name.
const MAX_SERVER_CHARS: usize = 32;
/// The most characters of a tool's name, as the server lists it, and of the name Claude Code gives it.
const MAX_TOOL_CHARS: usize = 64;
/// The start of the name Claude Code gives a tool of the door's MCP server, before `<server>__<tool>`.
const DOOR_PREFIX: &str = "mcp__door__";

/// An MCP server of a [`CatalogConfig`](crate::CatalogConfig), keyed by its name: 1 to 32 lowercase letters, digits
/// and `-`, not `app`, which is kept for the app's own tools. A run's door reaches it and gives the agent its tools;
/// the agent never sees its URL or its credential.
///
/// ```
/// use cicada_agents::{CatalogConfig, Mark};
///
/// let config: CatalogConfig = toml::from_str(r#"
///     [limits]
///     default = { time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }
///     max = { time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }
///     [mcp.github]
///     url = "https://api.githubcopilot.com/mcp/"
///     secret = "github-token"
///     [mcp.github.tools]
///     get_issue = { marks = ["untrusted"] }
///     create_issue = { marks = ["untrusted", "exit"] }
/// "#)?;
/// let github = &config.mcp["github"];
/// assert_eq!(github.url, "https://api.githubcopilot.com/mcp/", "kept as written");
/// assert_eq!(github.tools["get_issue"].marks, [Mark::Untrusted].into());
/// cicada_agents::Catalog::new(config)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct McpServerConfig {
    /// The server's URL, kept as written, a trailing `/` included: `https`, or `http` only to a loopback address, with
    /// no user, query or fragment ([`upstream_base`](cicada_sandbox::door::upstream_base)).
    pub url: String,
    /// The name of the secret in the host's [`SecretStore`](crate::SecretStore) whose value the door sends as
    /// `Authorization: Bearer`: one or more of `A-Za-z0-9._-`, not `.` or `..`. None for a server that needs no
    /// credential.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// The tools a run may ask for, at least one, by their names as the server lists them: 1 to 64 letters, digits,
    /// `_` and `-`, and no longer than Claude Code's name of it, `mcp__door__<server>__<tool>`, allows within the API's
    /// 64 characters.
    pub tools: BTreeMap<String, McpToolConfig>,
}

impl McpServerConfig {
    /// The server at `url`, with no secret and no tool yet; add its tools to [`tools`](Self::tools).
    pub fn new(url: impl Into<String>) -> Self {
        McpServerConfig { url: url.into(), secret: None, tools: BTreeMap::new() }
    }
}

/// A tool of an [`McpServerConfig`]: its trifecta marks, which the host must give, as a tool reaches whatever its
/// server's credential opens and the catalog cannot see what that is. No mark is forced: `[]` is allowed, and a
/// read-only tool may be marked without [`Mark::Exit`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct McpToolConfig {
    /// The marks; required.
    pub marks: BTreeSet<Mark>,
}

impl McpToolConfig {
    /// A tool with `marks`.
    pub fn new(marks: impl IntoIterator<Item = Mark>) -> Self {
        McpToolConfig { marks: marks.into_iter().collect() }
    }
}

/// An MCP server a run gets, with the tools its spec asked for, for the node to give the run's door.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ResolvedServer {
    /// The server's name in the catalog.
    pub name: String,
    /// Its URL, as the catalog has it.
    pub url: String,
    /// The name of the secret that holds its credential; none for a server without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// The tools the run may use, in the catalog's order.
    pub tools: Vec<String>,
}

impl ResolvedServer {
    /// The server `name` at `url` with `tools`, and no secret.
    pub fn new(
        name: impl Into<String>,
        url: impl Into<String>,
        tools: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        ResolvedServer {
            name: name.into(),
            url: url.into(),
            secret: None,
            tools: tools.into_iter().map(Into::into).collect(),
        }
    }

    /// Checks it by the catalog's rules, the reserved name `app` included, and each tool given once; `Err` with why,
    /// naming the server.
    pub(crate) fn check(&self) -> Result<(), String> {
        let server = |why: String| format!("server {}: {why}", quoted(&self.name));
        check_server(&self.name, &self.url, self.secret.as_deref()).map_err(server)?;
        if self.tools.is_empty() {
            return Err(server("it has no tool".into()));
        }
        let mut seen = BTreeSet::new();
        for tool in &self.tools {
            let tool_error = |why: String| server(format!("tool {}: {why}", quoted(tool)));
            check_tool(&self.name, tool).map_err(tool_error)?;
            if !seen.insert(tool) {
                return Err(tool_error("given twice".into()));
            }
        }
        Ok(())
    }
}

/// Whether `name` is a server's name: 1 to 32 lowercase letters, digits and `-`. No `_`, so that the first `__` of
/// the door's `<server>__<tool>` ends the server's name.
fn is_server_name(name: &str) -> bool {
    (1..=MAX_SERVER_CHARS).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Whether `name` is a tool's name: 1 to 64 letters, digits, `_` and `-`.
fn is_tool_name(name: &str) -> bool {
    (1..=MAX_TOOL_CHARS).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Checks a server's name, URL and secret's name; `Err` with why.
pub(crate) fn check_server(name: &str, url: &str, secret: Option<&str>) -> Result<(), String> {
    if !is_server_name(name) {
        return Err(format!("not a server's name, 1 to {MAX_SERVER_CHARS} lowercase letters, digits and -"));
    }
    if name == APP {
        return Err(format!("{APP:?} is kept for the app's own tools"));
    }
    upstream_base(url).map_err(|why| format!("url {}: the door would refuse it: {why}", quoted(url)))?;
    if let Some(secret) = secret {
        check_secret_name(secret).map_err(|why| format!("secret {}: {why}", quoted(secret)))?;
    }
    Ok(())
}

/// Checks the name of a tool of `server`, and the length of Claude Code's name of it; `Err` with why.
pub(crate) fn check_tool(server: &str, tool: &str) -> Result<(), String> {
    if !is_tool_name(tool) {
        return Err(format!("not a tool's name, 1 to {MAX_TOOL_CHARS} letters, digits, _ and -"));
    }
    let given = format!("{DOOR_PREFIX}{server}__{tool}");
    if given.len() > MAX_TOOL_CHARS {
        return Err(format!(
            "Claude Code would name it {given}, {} characters, over the API's {MAX_TOOL_CHARS}",
            given.len()
        ));
    }
    Ok(())
}

/// A spec's tool `<server>/<tool>` split in two, when each part is a name of its kind.
pub(crate) fn split_tool(tool: &str) -> Option<(&str, &str)> {
    tool.split_once('/').filter(|(server, name)| is_server_name(server) && is_tool_name(name))
}
