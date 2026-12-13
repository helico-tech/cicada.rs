//! The remote MCP servers whose tools a run may call through the door's MCP endpoint (ADR 0097, part 7):
//! [`McpServer`] and its rule.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{below_input, url_rule};

/// The name of the app's own tools, whose server may be plain HTTP to any host: the app's own node.
const APP: &str = "app";

/// The most characters of a server's name.
const NAME_CHARS: usize = 32;

/// The most characters of a tool's name.
const TOOL_CHARS: usize = 64;

/// One remote MCP server whose tools the run may call through the door, as `DoorFile.mcp` lists it: its name, the URL
/// of its MCP endpoint, the file of its credential, if it has one, and the tools the run may call.
///
/// The door lists each tool as `<name>__<tool>`, with the server's own definition, and sends a call of one to `url`
/// with the credential, its trailing whitespace trimmed, as `Authorization: Bearer`, or with no `Authorization`
/// without a credential file; the agent never sees it.
///
/// ```
/// use cicada_sandbox::door::McpServer;
///
/// let github = McpServer::new("github", "https://api.githubcopilot.com/mcp/")
///     .credential_file("mcp/github.token")
///     .tool("create_issue")
///     .tool("get_issue");
/// assert!(github.check().is_ok());
/// assert!(McpServer::new("docs", "https://docs.example.com/mcp").tool("search").check().is_ok(), "no credential");
/// assert!(McpServer::new("git_hub", "https://example.com/mcp").tool("a").check().is_err());
/// assert!(McpServer::new("github", "https://example.com/mcp").check().is_err(), "no tools");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[non_exhaustive]
pub struct McpServer {
    /// The server's name: 1 to 32 lowercase letters, digits and `-`, so that the first `__` of a door tool's name ends
    /// it.
    pub name: String,
    /// The URL of the server's MCP endpoint, used as written: `https`, or `http` only to a loopback address, for tests,
    /// with a host and no user, query or fragment. The server named `app`, the app's own node, may be `http` to any
    /// host.
    pub url: String,
    /// The file of the server's credential, relative to the input folder; its trailing whitespace is trimmed. None by
    /// default, and not written when there is none: the server is called with no `Authorization`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_file: Option<PathBuf>,
    /// The tools of the server the run may call, by the server's own names: 1 to 64 of `A-Z a-z 0-9 _ -` each.
    pub tools: Vec<String>,
}

impl McpServer {
    /// The server `name` at `url`, with no credential and no tool yet.
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> Self {
        McpServer { name: name.into(), url: url.into(), credential_file: None, tools: Vec::new() }
    }

    /// The same server, its credential in `file`, relative to the input folder.
    pub fn credential_file(mut self, file: impl Into<PathBuf>) -> Self {
        self.credential_file = Some(file.into());
        self
    }

    /// Lets the run call the server's tool `name`.
    pub fn tool(mut self, name: impl Into<String>) -> Self {
        self.tools.push(name.into());
        self
    }

    /// `Err` with why, unless the name is 1 to 32 lowercase letters, digits and `-`, the URL passes the upstream's
    /// rule ([`upstream_base`](super::upstream_base)), or for the server `app` is `http` to any host too, a credential
    /// file is a path below the input folder, and there
    /// is at least one tool, each of 1 to 64 of `A-Z a-z 0-9 _ -` and given once.
    pub fn check(&self) -> Result<(), String> {
        let name = &self.name;
        let fits = !name.is_empty()
            && name.len() <= NAME_CHARS
            && name.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if !fits {
            return Err(format!(
                "door.json's mcp server {name:?} is not named by 1 to {NAME_CHARS} lowercase letters, digits and -"
            ));
        }
        url_rule(&format!("mcp server {name:?}'s url"), &self.url, name == APP)?;
        if let Some(file) = self.credential_file.as_deref().filter(|file| !below_input(file)) {
            return Err(format!(
                "door.json's mcp server {name:?} has a credentialFile {} that is not a path below the input folder",
                file.display()
            ));
        }
        if self.tools.is_empty() {
            return Err(format!("door.json's mcp server {name:?} has no tools"));
        }
        for (at, tool) in self.tools.iter().enumerate() {
            let fits = !tool.is_empty()
                && tool.len() <= TOOL_CHARS
                && tool.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
            if !fits {
                return Err(format!(
                    "door.json's mcp server {name:?} has a tool {tool:?} that is not 1 to {TOOL_CHARS} of A-Z a-z 0-9 _ -"
                ));
            }
            if self.tools[..at].contains(tool) {
                return Err(format!("door.json's mcp server {name:?} has the tool {tool:?} twice"));
            }
        }
        Ok(())
    }

    /// The path of the credential file in the input folder `input`, if the server has one.
    pub fn credential_path(&self, input: &Path) -> Option<PathBuf> {
        self.credential_file.as_ref().map(|file| input.join(file))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::super::DoorFile;

    fn file(mcp: Value) -> Value {
        let price = json!({"input": 5, "output": 25, "cacheWrite5m": 6.25, "cacheWrite1h": 10, "cacheRead": 0.5,
            "serverToolRequest": 0.01, "contextTokens": 200000});
        json!({"format": 1, "token": "run-token", "upstream": "https://api.anthropic.com", "keyFile": "anthropic.key",
            "budget": 10, "prices": {"claude-opus-5-5": price}, "mcp": mcp})
    }

    fn github() -> Value {
        json!({"name": "github", "url": "https://api.githubcopilot.com/mcp/", "credentialFile": "github.token",
            "tools": ["create_issue", "get-issue"]})
    }

    fn parse(mcp: Value) -> Result<DoorFile, String> {
        DoorFile::parse(&file(mcp).to_string())
    }

    #[test]
    fn a_good_entry_parses_and_writes_as_it_came() {
        let local = json!({"name": "docs-2", "url": "http://127.0.0.1:9000/mcp", "tools": ["search"]});
        let parsed = parse(json!([github(), local.clone()])).unwrap();
        assert_eq!(parsed.mcp.len(), 2);
        assert_eq!(parsed.mcp[0].tools, ["create_issue", "get-issue"]);
        assert_eq!(parsed.mcp[1].credential_file, None);
        let written: Value = serde_json::to_value(&parsed).unwrap();
        assert_eq!(written["mcp"][0], github(), "the URL as written, its trailing / kept");
        assert_eq!(written["mcp"][1], local, "no credentialFile written without one");
    }

    #[test]
    fn a_file_without_mcp_parses_and_writes_as_before() {
        let mut without = file(json!([]));
        without.as_object_mut().unwrap().remove("mcp");
        let parsed = DoorFile::parse(&without.to_string()).unwrap();
        assert!(parsed.mcp.is_empty());
        let written = serde_json::to_value(&parsed).unwrap();
        assert!(written.get("mcp").is_none(), "no mcp written: {written}");
        let keys = |value: &Value| value.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys(&written), keys(&without));
        assert_eq!(DoorFile::parse(&written.to_string()).unwrap(), parsed);
        assert_eq!(DoorFile::parse(&file(json!([])).to_string()).unwrap(), parsed, "an empty list is none");
    }

    #[test]
    fn each_bad_entry_fails_the_parse() {
        let with = |key: &str, value: Value| {
            let mut entry = github();
            entry[key] = value;
            entry
        };
        let cases = [
            ("not named by 1 to 32", json!([with("name", json!("git_hub"))])),
            ("not named by 1 to 32", json!([with("name", json!("GitHub"))])),
            ("not named by 1 to 32", json!([with("name", json!(""))])),
            ("not named by 1 to 32", json!([with("name", json!("a".repeat(33)))])),
            ("twice", json!([github(), github()])),
            ("not https", json!([with("url", json!("http://api.githubcopilot.com/mcp"))])),
            ("is no URL", json!([with("url", json!("not a url"))])),
            ("has a user", json!([with("url", json!("https://user@api.githubcopilot.com/mcp"))])),
            ("query or a fragment", json!([with("url", json!("https://api.githubcopilot.com/mcp?a=1"))])),
            ("not a path below", json!([with("credentialFile", json!("../github.token"))])),
            ("not a path below", json!([with("credentialFile", json!("/run/secrets/github"))])),
            ("not a path below", json!([with("credentialFile", json!(""))])),
            ("has no tools", json!([with("tools", json!([]))])),
            (
                "missing field `tools`",
                json!([{"name": "github", "url": "https://example.com/mcp",
                "credentialFile": "github.token"}]),
            ),
            ("not 1 to 64", json!([with("tools", json!(["create issue"]))])),
            ("not 1 to 64", json!([with("tools", json!([""]))])),
            ("not 1 to 64", json!([with("tools", json!(["t".repeat(65)]))])),
            ("the tool \"a\" twice", json!([with("tools", json!(["a", "b", "a"]))])),
            ("unknown field `headers`", json!([with("headers", json!({}))])),
        ];
        for (needle, mcp) in cases {
            let error = parse(mcp.clone()).unwrap_err();
            assert!(error.contains(needle), "{mcp}: {error}");
        }
    }

    /// Scenarios: The app over HTTP, and Another server over HTTP. The server `app` may be plain HTTP to any host, with
    /// the rest of the rule kept; another server may not.
    #[test]
    fn only_the_app_may_be_plain_http_to_any_host() {
        let app = json!({"name": "app", "url": "http://node:8080/agent-runs/agent-run/r1/mcp",
            "credentialFile": "mcp-app.key", "tools": ["lookup"]});
        assert_eq!(parse(json!([app.clone(), github()])).unwrap().mcp[0].url, app["url"]);
        let error = parse(json!([{"name": "github", "url": "http://example.com/mcp", "tools": ["a"]}])).unwrap_err();
        assert!(error.contains("is not https, nor http to a loopback address"), "{error}");
        for (url, needle) in [
            ("ftp://node/mcp", "is not https"),
            ("http://user@node:8080/mcp", "has a user"),
            ("http://node:8080/mcp?run=1", "query or a fragment"),
        ] {
            let mut app = app.clone();
            app["url"] = json!(url);
            let error = parse(json!([app])).unwrap_err();
            assert!(error.contains(needle), "{url}: {error}");
        }
    }

    #[test]
    fn the_longest_names_pass() {
        let entry = json!({"name": "a".repeat(32), "url": "https://example.com/mcp", "credentialFile": "k",
            "tools": ["T".repeat(64), "under_score-dash"]});
        assert!(parse(json!([entry])).is_ok());
    }
}
