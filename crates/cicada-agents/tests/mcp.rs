//! A run's tools from MCP servers (`specs/agent-spec`, "A run's tools from MCP servers"): the catalog's servers, a
//! spec's tools, what the run gets of them, and their marks in the trifecta rule.

use std::collections::BTreeSet;

use cicada_agents::{
    AppToolsConfig, Author, Catalog, CatalogConfig, Mark, McpServerConfig, McpToolConfig, Resolved, ResolvedServer,
    RunSpec,
};
use serde_json::{Value, json};

/// A catalog with a mount and the server `github`, with three tools: `get_issue` marked `untrusted`, `create_issue`
/// `untrusted` and `exit`, and `push` all three.
fn sample() -> Value {
    json!({
        "images": {"node-agent": {"reference": "registry.example.com/agents/node@sha256:abc"}},
        "mounts": {"mirror": {"kind": "volume", "source": "factory-mirror", "target": "/mnt/mirror"}},
        "limits": {
            "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296u64, "outputBytes": 104857600},
            "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8589934592u64, "outputBytes": 1073741824}
        },
        "egress": {"registries": {"hosts": [{"host": "registry.npmjs.org"}]}},
        "mcp": {
            "github": {
                "url": "https://api.githubcopilot.com/mcp/",
                "secret": "github-token",
                "tools": {
                    "get_issue": {"marks": ["untrusted"]},
                    "create_issue": {"marks": ["untrusted", "exit"]},
                    "push": {"marks": ["private", "untrusted", "exit"]}
                }
            },
            "docs": {"url": "http://127.0.0.1:9000/mcp", "tools": {"search": {"marks": []}}}
        }
    })
}

fn catalog(config: Value) -> Catalog {
    Catalog::new(serde_json::from_value(config).expect("a config")).expect("a catalog")
}

/// The entry and the message of a catalog that fails to load.
fn fails(config: Value) -> (String, String) {
    let error = Catalog::new(serde_json::from_value(config).expect("a config")).expect_err("a bad catalog");
    (error.entry, error.message)
}

/// A spec of `harness` asking for `tools`, with `extra` fields.
fn spec_of(harness: Value, tools: Value, extra: Value) -> RunSpec {
    let mut json = json!({"harness": harness, "image": "node-agent", "prompt": "File it", "tools": tools});
    json.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    serde_json::from_value(json).expect("a spec")
}

/// A Claude Code spec asking for `tools`, with `extra` fields.
fn spec(tools: Value, extra: Value) -> RunSpec {
    spec_of(json!({"kind": "claudeCode"}), tools, extra)
}

fn writer() -> Author {
    Author::new("ann", ["writers"])
}

fn resolve(catalog: &Catalog, spec: &RunSpec) -> Resolved {
    catalog.resolve(spec, &writer()).expect("resolved")
}

/// The rule and the message of a refusal.
fn refused(catalog: &Catalog, spec: &RunSpec) -> (String, String) {
    let refusal = catalog.resolve(spec, &writer()).expect_err("a refusal");
    (refusal.rule, refusal.message)
}

fn parts(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| part.to_string()).collect()
}

/// The catalog's servers from TOML, with two marked tools; the URL kept as written, a server without a secret left
/// without one in the JSON, and the JSON read back.
#[test]
fn a_server_and_its_marked_tools_read_from_toml() {
    let config: CatalogConfig = toml::from_str(
        r#"
        [limits]
        default = { time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }
        max = { time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }
        [mcp.github]
        url = "https://api.githubcopilot.com/mcp/"
        secret = "github-token"
        [mcp.github.tools]
        get_issue = { marks = ["untrusted"] }
        create_issue = { marks = ["untrusted", "exit"] }
        [mcp.docs]
        url = "https://docs.example.com/mcp"
        tools = { search = { marks = [] } }
        "#,
    )
    .unwrap();
    let github = &config.mcp["github"];
    assert_eq!(github.url, "https://api.githubcopilot.com/mcp/");
    assert_eq!(github.secret.as_deref(), Some("github-token"));
    assert_eq!(github.tools["get_issue"], McpToolConfig::new([Mark::Untrusted]));
    assert_eq!(github.tools["create_issue"].marks, BTreeSet::from([Mark::Untrusted, Mark::Exit]));
    let mut docs = McpServerConfig::new("https://docs.example.com/mcp");
    docs.tools.insert("search".into(), McpToolConfig::new([]));
    assert_eq!(config.mcp["docs"], docs);
    let json = serde_json::to_value(&config).unwrap();
    assert_eq!(json["mcp"]["docs"], json!({"url": "https://docs.example.com/mcp", "tools": {"search": {"marks": []}}}));
    assert_eq!(serde_json::from_value::<CatalogConfig>(json).unwrap(), config);
    Catalog::new(config).unwrap();
    // A catalog without servers leaves them out.
    let mut plain = sample();
    plain.as_object_mut().unwrap().remove("mcp");
    let plain: CatalogConfig = serde_json::from_value(plain).unwrap();
    assert!(serde_json::to_value(&plain).unwrap().get("mcp").is_none());
}

/// Scenario: A bad server. Each cause fails to load, naming the entry; a tool without marks fails to parse.
#[test]
fn a_bad_server_fails_to_load() {
    let tools = json!({"search": {"marks": []}});
    for name in ["app", "GitHub", "git_hub", "git hub", "", &"a".repeat(33)] {
        let mut config = sample();
        config["mcp"][name] = json!({"url": "https://mcp.example.com/", "tools": tools});
        let (entry, message) = fails(config);
        assert_eq!(entry, format!("mcp.{name}"));
        let expected =
            if name == "app" { r#""app" is kept for the app's own tools"# } else { "not a server's name, 1 to 32" };
        assert!(message.starts_with(expected), "{name}: {message}");
    }
    // 32 characters of lowercase letters, digits and `-` load.
    let mut config = sample();
    config["mcp"]["a-1".repeat(10) + "zz"] = json!({"url": "https://mcp.example.com/", "tools": {"t": {"marks": []}}});
    catalog(config);

    for url in ["http://mcp.example.com/", "https://user@mcp.example.com/", "https://mcp.example.com/?q=1", "mcp"] {
        let mut config = sample();
        config["mcp"]["docs"]["url"] = json!(url);
        let (entry, message) = fails(config);
        assert_eq!(entry, "mcp.docs");
        assert!(message.starts_with(&format!("url {url:?}: the door would refuse it: ")), "{message}");
    }
    for secret in ["", "..", "github/token"] {
        let mut config = sample();
        config["mcp"]["github"]["secret"] = json!(secret);
        let (entry, message) = fails(config);
        assert_eq!(entry, "mcp.github");
        assert!(message.starts_with(&format!("secret {secret:?}: not a secret's name")), "{message}");
    }
    let mut config = sample();
    config["mcp"]["docs"]["tools"] = json!({});
    assert_eq!(fails(config), ("mcp.docs".into(), "it lists no tool".into()));

    for tool in ["create issue", "create.issue", "", &"t".repeat(65)] {
        let mut config = sample();
        config["mcp"]["docs"]["tools"][tool] = json!({"marks": []});
        let (entry, message) = fails(config);
        assert_eq!(entry, format!("mcp.docs.tools.{tool}"));
        assert_eq!(message, "not a tool's name, 1 to 64 letters, digits, _ and -");
    }
    // `mcp__door__docs__` is 17 characters: a tool of 47 is 64 in all and loads, one of 48 is over.
    let mut config = sample();
    config["mcp"]["docs"]["tools"]["t".repeat(47)] = json!({"marks": []});
    catalog(config);
    let mut config = sample();
    let long = "t".repeat(48);
    config["mcp"]["docs"]["tools"][&long] = json!({"marks": []});
    let (entry, message) = fails(config);
    assert_eq!(entry, format!("mcp.docs.tools.{long}"));
    assert_eq!(message, format!("Claude Code would name it mcp__door__docs__{long}, 65 characters, over the API's 64"));

    // A tool without marks, or with an unknown field, fails to parse; so does a server with one.
    let mut config = sample();
    config["mcp"]["docs"]["tools"]["search"] = json!({});
    assert!(serde_json::from_value::<CatalogConfig>(config).unwrap_err().to_string().contains("marks"));
    let mut config = sample();
    config["mcp"]["docs"]["tools"]["search"]["max"] = json!(5);
    assert!(serde_json::from_value::<CatalogConfig>(config).is_err());
    let mut config = sample();
    config["mcp"]["docs"]["headers"] = json!({});
    assert!(serde_json::from_value::<CatalogConfig>(config).is_err());
}

/// Scenario: A listed tool. `github/create_issue` resolves under its server, with its URL and secret; a repeat is
/// used once, the tools are in the catalog's order, and the tool's marks are in the run's.
#[test]
fn a_listed_tool_resolves_under_its_server() {
    let catalog = catalog(sample());
    let resolved = resolve(&catalog, &spec(json!(["github/create_issue"]), json!({})));
    let mut github = ResolvedServer::new("github", "https://api.githubcopilot.com/mcp/", ["create_issue"]);
    github.secret = Some("github-token".into());
    assert_eq!(resolved.tools, [github]);
    assert!(resolved.marks.private.is_empty());
    assert_eq!(resolved.marks.untrusted, parts(&["tool github/create_issue"]));
    assert_eq!(resolved.marks.exit, parts(&["tool github/create_issue"]));
    let json = serde_json::to_value(&resolved).unwrap();
    assert_eq!(
        json["tools"],
        json!([{"name": "github", "url": "https://api.githubcopilot.com/mcp/", "secret": "github-token",
            "tools": ["create_issue"]}])
    );
    assert_eq!(serde_json::from_value::<Resolved>(json).unwrap(), resolved);

    let tools = json!(["github/get_issue", "docs/search", "github/create_issue", "github/get_issue"]);
    let resolved = resolve(&catalog, &spec(tools, json!({})));
    let names: Vec<(&str, &[String])> =
        resolved.tools.iter().map(|server| (server.name.as_str(), server.tools.as_slice())).collect();
    assert_eq!(names, [("docs", &parts(&["search"])[..]), ("github", &parts(&["create_issue", "get_issue"])[..])]);
    assert_eq!(resolved.tools[0].secret, None);
    assert_eq!(resolved.marks.untrusted, parts(&["tool github/get_issue", "tool github/create_issue"]));
    assert_eq!(resolved.marks.exit, parts(&["tool github/create_issue"]), "no mark forced");

    // A spec that asks none: none, left out of the JSON, and of the spec's.
    let plain = resolve(&catalog, &spec(json!([]), json!({})));
    assert!(plain.tools.is_empty());
    assert!(serde_json::to_value(&plain).unwrap().get("tools").is_none());
    assert!(serde_json::to_value(spec(json!([]), json!({}))).unwrap().get("tools").is_none());
}

/// The spec's JSON with `tools` reads back as written; without it, as before.
#[test]
fn the_specs_json_with_and_without_tools() {
    let with = spec(json!(["github/create_issue"]), json!({}));
    assert_eq!(with.tools, ["github/create_issue"]);
    let json = serde_json::to_value(&with).unwrap();
    assert_eq!(json["tools"], json!(["github/create_issue"]));
    assert_eq!(serde_json::from_value::<RunSpec>(json).unwrap(), with);
    let without: RunSpec =
        serde_json::from_value(json!({"harness": {"kind": "claudeCode"}, "image": "node-agent", "prompt": "Fix it"}))
            .unwrap();
    assert!(without.tools.is_empty());
    assert_eq!(
        serde_json::to_value(&without).unwrap(),
        json!({"harness": {"kind": "claudeCode"}, "image": "node-agent", "prompt": "Fix it"})
    );
}

/// Scenario: A bad tool name. Refused with `tool.name` by the spec's own check, after `egress.harness` and before
/// `changes.checkout`; the reserved `app` is a name, which the catalog does not list.
#[test]
fn a_bad_tool_name_is_refused() {
    let catalog = catalog(sample());
    for tool in ["github", "github/create issue", "GitHub/create_issue", "git_hub/x", "/x", "github/", "a/b/c"] {
        let spec = spec(json!(["github/get_issue", tool]), json!({}));
        let (rule, message) = refused(&catalog, &spec);
        assert_eq!(rule, "tool.name", "{tool}");
        assert!(message.starts_with(&format!("tool {tool:?}: a tool is <server>/<tool>")), "{message}");
        assert_eq!(spec.check().unwrap_err().rule, "tool.name");
    }
    let bad = json!(["github"]);
    let egress = spec_of(json!({"kind": "command", "argv": ["true"]}), bad.clone(), json!({"egress": "registries"}));
    assert_eq!(egress.check().unwrap_err().rule, "egress.harness", "after egress.harness");
    let changes = spec(bad, json!({"changes": true}));
    assert_eq!(changes.check().unwrap_err().rule, "tool.name", "before changes.checkout");
    assert_eq!(refused(&catalog, &spec(json!(["app/run_tests"]), json!({}))).0, "tool.unknown");
}

/// Scenario: A command run with tools. Refused with `tool.harness`, after `tool.name`.
#[test]
fn a_command_run_with_tools_is_refused() {
    let command = json!({"kind": "command", "argv": ["true"]});
    let spec = spec_of(command.clone(), json!(["github/get_issue"]), json!({}));
    let refusal = spec.check().unwrap_err();
    assert_eq!(refusal.rule, "tool.harness");
    assert_eq!(refusal.message, r#"tool "github/get_issue": only a claudeCode run has a door to reach it through"#);
    let named = spec_of(command, json!(["github/get_issue", "github"]), json!({}));
    assert_eq!(named.check().unwrap_err().rule, "tool.name", "after tool.name");
}

/// Scenario: An unknown tool. A server or a tool the catalog does not list is refused with `tool.unknown`, after
/// `egress.unknown` and before the limits.
#[test]
fn an_unknown_tool_is_refused() {
    let catalog = catalog(sample());
    let (rule, message) = refused(&catalog, &spec(json!(["gitlab/get_issue"]), json!({})));
    assert_eq!(rule, "tool.unknown");
    assert_eq!(message, r#"tool "gitlab/get_issue": server "gitlab" is not in the catalog"#);
    let (rule, message) = refused(&catalog, &spec(json!(["github/get_issue", "github/merge"]), json!({})));
    assert_eq!(rule, "tool.unknown");
    assert_eq!(message, r#"tool "github/merge": not one of server "github"'s tools"#);
    let egress = spec(json!(["github/merge"]), json!({"egress": "unknown"}));
    assert_eq!(refused(&catalog, &egress).0, "egress.unknown", "after egress.unknown");
    let limits = spec(json!(["github/merge"]), json!({"limits": {"time": "PT3H"}}));
    assert_eq!(refused(&catalog, &limits).0, "tool.unknown", "before the limits");
}

/// Scenario: A tool that brings all three. Refused with `trifecta`, naming the tool; one marked `[untrusted, exit]`
/// resolves alone, and is refused beside a private mount.
#[test]
fn a_tool_that_brings_all_three_is_refused() {
    let catalog = catalog(sample());
    let (rule, message) = refused(&catalog, &spec(json!(["github/push"]), json!({})));
    assert_eq!(rule, "trifecta");
    assert_eq!(
        message,
        "the run would hold private data (tool github/push), read untrusted content (tool github/push) and have a way \
         out (tool github/push): the catalog must mark one of them otherwise"
    );
    resolve(&catalog, &spec(json!(["github/create_issue"]), json!({})));
    let (rule, message) = refused(&catalog, &spec(json!(["github/create_issue"]), json!({"mounts": ["mirror"]})));
    assert_eq!(rule, "trifecta");
    assert!(message.starts_with("the run would hold private data (mount mirror), read untrusted content (tool"));
    // A read-only tool marked without `exit` beside a private mount resolves.
    let resolved = resolve(&catalog, &spec(json!(["github/get_issue"]), json!({"mounts": ["mirror"]})));
    assert!(resolved.marks.exit.is_empty());
}

/// [`sample`] with an app section: `lookup` marked `private` and `echo` with no mark, at the node's URL, plain HTTP.
fn with_app() -> Value {
    let mut config = sample();
    config["app"] = json!({"url": "http://factory-node:8080/", "secret": "app-tools",
        "tools": {"lookup": {"marks": ["private"]}, "echo": {"marks": []}}});
    config
}

/// The app section from TOML over plain HTTP, kept as written, and its JSON read back; a catalog without one leaves it
/// out.
#[test]
fn an_app_section_reads_from_toml_with_http() {
    let config: CatalogConfig = toml::from_str(
        r#"
        [limits]
        default = { time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }
        max = { time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }
        [app]
        url = "http://factory-node:8080"
        secret = "app-tools"
        [app.tools]
        lookup = { marks = ["private"] }
        "#,
    )
    .unwrap();
    let mut app = AppToolsConfig::new("http://factory-node:8080", "app-tools");
    app.tools.insert("lookup".into(), McpToolConfig::new([Mark::Private]));
    assert_eq!(config.app.as_ref(), Some(&app));
    let json = serde_json::to_value(&config).unwrap();
    assert_eq!(
        json["app"],
        json!({"url": "http://factory-node:8080", "secret": "app-tools", "tools": {"lookup": {"marks": ["private"]}}})
    );
    assert_eq!(serde_json::from_value::<CatalogConfig>(json).unwrap(), config);
    Catalog::new(config).unwrap();
    let plain: CatalogConfig = serde_json::from_value(sample()).unwrap();
    assert!(serde_json::to_value(&plain).unwrap().get("app").is_none());
}

/// The TOML error of a catalog whose app section is `section`.
fn toml_app_error(section: &str) -> String {
    let text = format!(
        r#"
        [limits]
        default = {{ time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }}
        max = {{ time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }}
        [app]
        {section}
        "#
    );
    toml::from_str::<CatalogConfig>(&text).unwrap_err().to_string()
}

/// Scenario: No secret. An app section without a secret or without tools fails to parse, naming the section; one
/// with a bad URL, a bad secret's name, no tool or a bad tool fails to load, naming its entry.
#[test]
fn a_bad_app_section_fails_to_load() {
    let error = toml_app_error("url = \"http://node:8080\"\ntools = { lookup = { marks = [] } }");
    assert!(error.contains("[app]") && error.contains("missing field `secret`"), "{error}");
    let error = toml_app_error("url = \"http://node:8080\"\nsecret = \"app-tools\"");
    assert!(error.contains("[app]") && error.contains("missing field `tools`"), "{error}");

    for url in ["ftp://node/", "http://user@node:8080", "http://node:8080/?q=1", "http://node:8080/#a", "x"] {
        let mut config = with_app();
        config["app"]["url"] = json!(url);
        let (entry, message) = fails(config);
        assert_eq!(entry, "app", "{url}");
        assert!(message.starts_with(&format!("url {url:?}: ")), "{url}: {message}");
    }
    for url in ["https://factory.example.com", "http://10.0.0.7:8080/base/", "http://host.docker.internal:9000"] {
        let mut config = with_app();
        config["app"]["url"] = json!(url);
        catalog(config);
    }
    for secret in ["", "..", "app/tools"] {
        let mut config = with_app();
        config["app"]["secret"] = json!(secret);
        let (entry, message) = fails(config);
        assert_eq!(entry, "app");
        assert!(message.starts_with(&format!("secret {secret:?}: not a secret's name")), "{message}");
    }
    let mut config = with_app();
    config["app"]["tools"] = json!({});
    assert_eq!(fails(config), ("app".into(), "it lists no tool".into()));
    let long = "t".repeat(49);
    for tool in ["look up", "", long.as_str()] {
        let mut config = with_app();
        config["app"]["tools"][tool] = json!({"marks": []});
        assert_eq!(fails(config).0, format!("app.tools.{tool}"));
    }
    // `mcp__door__app__` is 16 characters: a tool of 48 is 64 in all and loads.
    let mut config = with_app();
    config["app"]["tools"]["t".repeat(48)] = json!({"marks": []});
    catalog(config);
    let mut config = with_app();
    config["app"]["headers"] = json!({});
    assert!(serde_json::from_value::<CatalogConfig>(config).is_err(), "an unknown field");
}

/// Scenario: An app tool. `app/lookup` resolves into the app's server, with the section's URL and secret, apart from
/// the MCP servers; its mark `private` is among the run's, named `tool app/lookup`; a repeat is used once.
#[test]
fn an_app_tool_resolves_into_the_apps_server() {
    let catalog = catalog(with_app());
    let tools = json!(["app/lookup", "github/get_issue", "app/echo", "app/lookup"]);
    let resolved = resolve(&catalog, &spec(tools, json!({})));
    let mut app = ResolvedServer::new("app", "http://factory-node:8080/", ["echo", "lookup"]);
    app.secret = Some("app-tools".into());
    assert_eq!(resolved.app, Some(app));
    assert_eq!(resolved.tools.iter().map(|server| server.name.as_str()).collect::<Vec<_>>(), ["github"]);
    assert_eq!(resolved.marks.private, parts(&["tool app/lookup"]));
    assert_eq!(resolved.marks.untrusted, parts(&["tool github/get_issue"]));
    let json = serde_json::to_value(&resolved).unwrap();
    assert_eq!(
        json["app"],
        json!({"name": "app", "url": "http://factory-node:8080/", "secret": "app-tools", "tools": ["echo", "lookup"]})
    );
    assert_eq!(serde_json::from_value::<Resolved>(json).unwrap(), resolved);

    let plain = resolve(&catalog, &spec(json!(["github/get_issue"]), json!({})));
    assert_eq!(plain.app, None, "no app tool asked");
    assert!(serde_json::to_value(&plain).unwrap().get("app").is_none());
    // The app's marks count in the trifecta rule: `private` with GitHub's `untrusted` and `exit`.
    let (rule, message) = refused(&catalog, &spec(json!(["app/lookup", "github/create_issue"]), json!({})));
    assert_eq!(rule, "trifecta");
    assert!(message.starts_with("the run would hold private data (tool app/lookup), "), "{message}");
}

/// Scenario: An app tool the catalog does not list. Refused with `tool.unknown`, without an app section too.
#[test]
fn an_app_tool_the_catalog_does_not_list_is_refused() {
    let (rule, message) = refused(&catalog(with_app()), &spec(json!(["app/lookup", "app/delete"]), json!({})));
    assert_eq!(rule, "tool.unknown");
    assert_eq!(message, r#"tool "app/delete": not one of the app's tools"#);
    let (rule, message) = refused(&catalog(sample()), &spec(json!(["app/lookup"]), json!({})));
    assert_eq!(rule, "tool.unknown");
    assert_eq!(message, r#"tool "app/lookup": the catalog has no app section"#);
}
