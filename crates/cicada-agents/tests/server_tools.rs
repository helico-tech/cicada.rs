//! A run's server tools (`specs/agent-spec`, "A run's server tools"): the catalog's, a spec's, what the door gets of
//! them, and their marks in the trifecta rule.

use std::collections::BTreeSet;

use cicada_agents::{
    Author, Catalog, CatalogConfig, DoorConfig, HarnessSpec, LlmConfig, Mark, Resolved, RunSpec, ServerToolConfig,
};
use serde_json::{Value, json};

/// A catalog with a mount, an LLM section and its server tool `web_search`, each with its default marks.
fn sample() -> Value {
    json!({
        "images": {"node-agent": {"reference": "registry.example.com/agents/node@sha256:abc"}},
        "mounts": {"mirror": {"kind": "volume", "source": "factory-mirror", "target": "/mnt/mirror"}},
        "limits": {
            "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296u64, "outputBytes": 104857600},
            "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8589934592u64, "outputBytes": 1073741824}
        },
        "door": {
            "image": {"reference": "registry.example.com/agents/door@sha256:9b1d"},
            "egressNetwork": "agents-egress"
        },
        "llm": {
            "upstream": "https://api.anthropic.com",
            "keySecret": "anthropic-key",
            "defaultModel": "claude-opus-5-5",
            "budget": {"default": 20},
            "models": {"claude-opus-5-5": {
                "input": 5, "output": 25, "cacheWrite5m": 6.25, "cacheWrite1h": 10, "cacheRead": 0.5,
                "serverToolRequest": 0.01, "contextTokens": 1000000
            }},
            "serverTools": {"web_search": {}}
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

/// A Claude Code spec asking for the server tools `tools`, with `extra` fields.
fn spec(tools: Value, extra: Value) -> RunSpec {
    let mut json = json!({"harness": {"kind": "claudeCode", "serverTools": tools}, "image": "node-agent",
        "prompt": "Find it"});
    json.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    serde_json::from_value(json).expect("a spec")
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

/// The catalog's server tools from TOML: the default marks, a tool's own, and the default left out of the JSON.
#[test]
fn the_server_tools_and_their_default_marks_read_from_toml() {
    let config: CatalogConfig = toml::from_str(
        r#"
        [limits]
        default = { time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }
        max = { time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }
        [door]
        image = { reference = "registry.example.com/agents/door@sha256:9b1d0c3a" }
        egressNetwork = "agents-egress"
        [llm]
        upstream = "https://api.anthropic.com"
        keySecret = "anthropic-key"
        defaultModel = "claude-opus-5-5"
        budget = { default = 20 }
        [llm.models.claude-opus-5-5]
        input = 5
        output = 25
        cacheWrite5m = 6.25
        cacheWrite1h = 10
        cacheRead = 0.5
        serverToolRequest = 0.01
        contextTokens = 1000000
        [llm.serverTools.web_search]
        [llm.serverTools.code_execution]
        marks = []
        "#,
    )
    .unwrap();
    let llm = config.llm.as_ref().unwrap();
    let search = &llm.server_tools["web_search"];
    assert_eq!(*search, ServerToolConfig::new());
    assert_eq!(search.marks, BTreeSet::from([Mark::Untrusted, Mark::Exit]));
    assert_eq!(search.counted_marks(), BTreeSet::from([Mark::Untrusted, Mark::Exit]));
    let execution = &llm.server_tools["code_execution"];
    assert_eq!(execution.marks, BTreeSet::new());
    assert_eq!(execution.counted_marks(), BTreeSet::from([Mark::Exit]), "always a way out");
    let json = serde_json::to_value(&config).unwrap();
    assert_eq!(json["llm"]["serverTools"], json!({"code_execution": {"marks": []}, "web_search": {}}));
    assert_eq!(serde_json::from_value::<CatalogConfig>(json).unwrap(), config);
    Catalog::new(config).unwrap();
    // A section without server tools leaves them out.
    let mut plain = sample();
    plain["llm"].as_object_mut().unwrap().remove("serverTools");
    let plain: CatalogConfig = serde_json::from_value(plain).unwrap();
    assert!(serde_json::to_value(&plain).unwrap()["llm"].get("serverTools").is_none());
}

/// Scenario: A bad server tool in the catalog. A key that is not lowercase letters, digits and `_`, or that is the
/// start of another, fails to load, naming the key.
#[test]
fn a_bad_server_tool_fails_to_load() {
    for key in ["Web_search", "web-search", "web search", ""] {
        let mut config = sample();
        config["llm"]["serverTools"][key] = json!({});
        let (entry, message) = fails(config);
        assert_eq!(entry, format!("llm.serverTools.{key}"));
        assert_eq!(message, format!("{key:?}: not a server tool's type prefix, lowercase letters, digits and _"));
    }
    let mut config = sample();
    config["llm"]["serverTools"]["web"] = json!({"marks": []});
    let (entry, message) = fails(config);
    assert_eq!(entry, "llm.serverTools.web");
    assert_eq!(message, r#""web": the start of "web_search", which the door would let through under its marks"#);
    // Beside each other but neither the start of the other, they load.
    let mut config = sample();
    config["llm"]["serverTools"]["web_fetch"] = json!({});
    config["llm"]["serverTools"]["code_execution"] = json!({});
    catalog(config);
    // A tool with unknown fields fails to parse.
    let mut config = sample();
    config["llm"]["serverTools"]["web_search"] = json!({"max": 5});
    assert!(serde_json::from_value::<CatalogConfig>(config).is_err());
}

/// Scenario: A server tool the catalog names. Its type prefix is in the run's LLM section, a name given twice once,
/// and its marks in the run's.
#[test]
fn a_server_tool_the_catalog_names_resolves() {
    let catalog = catalog(sample());
    let resolved = resolve(&catalog, &spec(json!(["web_search", "web_search"]), json!({})));
    assert_eq!(resolved.llm.as_ref().unwrap().server_tools, ["web_search"]);
    assert!(resolved.marks.private.is_empty());
    assert_eq!(resolved.marks.untrusted, parts(&["serverTool web_search"]));
    assert_eq!(resolved.marks.exit, parts(&["serverTool web_search"]));
    let json = serde_json::to_value(&resolved).unwrap();
    assert_eq!(json["llm"]["serverTools"], json!(["web_search"]));
    assert_eq!(serde_json::from_value::<Resolved>(json).unwrap(), resolved);
    // A spec that asks none: none, left out of the JSON, and of the spec's.
    let plain = resolve(&catalog, &spec(json!([]), json!({})));
    assert!(plain.llm.as_ref().unwrap().server_tools.is_empty());
    assert!(serde_json::to_value(&plain).unwrap()["llm"].get("serverTools").is_none());
    let bare = spec(json!([]), json!({}));
    assert_eq!(serde_json::to_value(&bare).unwrap()["harness"], json!({"kind": "claudeCode"}));
    let HarnessSpec::ClaudeCode { server_tools, .. } = spec(json!(["web_search"]), json!({})).harness else {
        panic!("a claudeCode spec")
    };
    assert_eq!(server_tools, ["web_search"]);
}

/// Scenario: An unknown server tool. Refused with `llm.serverTool`, after `llm.model` and before `llm.budget`.
#[test]
fn an_unknown_server_tool_is_refused() {
    let catalog = catalog(sample());
    let (rule, message) = refused(&catalog, &spec(json!(["web_search", "web_fetch"]), json!({})));
    assert_eq!(rule, "llm.serverTool");
    assert_eq!(message, r#"server tool "web_fetch": not one of the catalog's"#);
    let model: RunSpec = serde_json::from_value(json!({
        "harness": {"kind": "claudeCode", "model": "gpt", "serverTools": ["web_fetch"]},
        "image": "node-agent", "prompt": "Find it"
    }))
    .unwrap();
    assert_eq!(refused(&catalog, &model).0, "llm.model", "after llm.model");
    let budget: RunSpec = serde_json::from_value(json!({
        "harness": {"kind": "claudeCode", "budget": 0, "serverTools": ["web_fetch"]},
        "image": "node-agent", "prompt": "Find it"
    }))
    .unwrap();
    assert_eq!(refused(&catalog, &budget).0, "llm.serverTool", "before llm.budget");
}

/// Scenario: A server tool with private data. A mount and `web_search` with their default marks are refused with
/// `trifecta`, naming both; with the mount marked `[]`, or the tool marked `exit` alone, it resolves.
#[test]
fn a_server_tool_with_private_data_is_refused() {
    let both = spec(json!(["web_search"]), json!({"mounts": ["mirror"]}));
    let (rule, message) = refused(&catalog(sample()), &both);
    assert_eq!(rule, "trifecta");
    assert_eq!(
        message,
        "the run would hold private data (mount mirror), read untrusted content (serverTool web_search) and have a \
         way out (serverTool web_search): the catalog must mark one of them otherwise"
    );

    let mut config = sample();
    config["mounts"]["mirror"]["marks"] = json!([]);
    let resolved = resolve(&catalog(config), &both);
    assert!(resolved.marks.private.is_empty());
    assert_eq!(resolved.llm.unwrap().server_tools, ["web_search"]);

    let mut config = sample();
    config["llm"]["serverTools"]["web_search"]["marks"] = json!([]);
    let resolved = resolve(&catalog(config), &both);
    assert_eq!(resolved.marks.private, parts(&["mount mirror"]));
    assert_eq!(resolved.marks.exit, parts(&["serverTool web_search"]), "always a way out");
}

/// `trifecta` is the catalog's last rule: a spec with an unknown model and the three marks is refused `llm.model`,
/// and one with a budget over the default `llm.budget`.
#[test]
fn trifecta_is_the_last_rule() {
    let catalog = catalog(sample());
    let with = |harness: Value| -> RunSpec {
        serde_json::from_value(
            json!({"harness": harness, "image": "node-agent", "prompt": "Find it", "mounts": ["mirror"]}),
        )
        .unwrap()
    };
    let model = with(json!({"kind": "claudeCode", "model": "gpt", "serverTools": ["web_search"]}));
    assert_eq!(refused(&catalog, &model).0, "llm.model");
    let budget = with(json!({"kind": "claudeCode", "budget": 21, "serverTools": ["web_search"]}));
    assert_eq!(refused(&catalog, &budget).0, "llm.budget");
    let three = with(json!({"kind": "claudeCode", "serverTools": ["web_search"]}));
    assert_eq!(refused(&catalog, &three).0, "trifecta");
}

/// A host's own policy gives a spec's server tools with `ResolvedLlm::server_tools`, which refuses a name the section
/// does not hold and uses a repeat once.
#[test]
fn resolved_llm_server_tools_refuses_an_unknown_name() {
    let door: DoorConfig = serde_json::from_value(sample()["door"].clone()).unwrap();
    let config: LlmConfig = serde_json::from_value(sample()["llm"].clone()).unwrap();
    let llm = cicada_agents::ResolvedLlm::new(&door, &config, "claude-opus-5-5", None).unwrap();
    assert!(llm.server_tools.is_empty(), "new sets none");
    let error = llm.clone().server_tools(&config, ["web_search", "web_fetch"]).unwrap_err();
    assert_eq!(error.message, r#"server tool "web_fetch": not one of the section's"#);
    let llm = llm.server_tools(&config, ["web_search", "web_search"]).unwrap();
    assert_eq!(llm.server_tools, ["web_search"]);
    assert!(llm.check().is_ok());
}
