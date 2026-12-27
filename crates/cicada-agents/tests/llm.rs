//! The catalog's LLM section (`specs/agent-spec`, "The catalog gives the LLM"): its checks, what a run gets of it,
//! and its exact amounts.

use cicada_agents::{
    Author, Catalog, CatalogConfig, DoorConfig, DoorLimits, HarnessSpec, ImageConfig, KeyKind, LlmBudget, LlmConfig,
    ModelPrices, PriceStep, Pull, Resolved, ResolvedImage, ResolvedLlm, RunSpec,
};
use proptest::prelude::*;
use serde_json::{Value, json};

const MIB: u64 = 1024 * 1024;

fn price() -> Value {
    json!({"input": 5, "output": 25, "cacheWrite5m": 6.25, "cacheWrite1h": 10, "cacheRead": 0.5,
        "serverToolRequest": 0.01, "contextTokens": 1_000_000})
}

/// The catalog's door section.
fn door() -> Value {
    json!({
        "image": {"reference": "registry.example.com/agents/door@sha256:9b1d", "runtime": "runsc"},
        "egressNetwork": "agents-egress"
    })
}

fn section() -> Value {
    json!({
        "upstream": "https://api.anthropic.com",
        "keySecret": "anthropic-key",
        "models": {"claude-opus-5-5": price(), "claude-haiku-5-5": price()},
        "defaultModel": "claude-opus-5-5",
        "betas": ["claude-code-20250219", "interleaved-thinking-2025-05-14"],
        "budget": {"default": 20}
    })
}

fn config(llm: Value) -> Value {
    json!({
        "images": {"node-agent": {"reference": "registry.example.com/agents/node@sha256:abc"}},
        "limits": {
            "default": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4096 * MIB, "outputBytes": 100 * MIB},
            "max": {"time": "PT2H", "cpuMillis": 4000, "memoryBytes": 8192 * MIB, "outputBytes": 1024 * MIB}
        },
        "door": door(),
        "llm": llm
    })
}

/// The catalog of `llm`, or its error's text.
fn catalog(llm: Value) -> Result<Catalog, String> {
    let config: CatalogConfig = serde_json::from_value(config(llm)).map_err(|error| error.to_string())?;
    Catalog::new(config).map_err(|error| error.to_string())
}

/// The section with `path` (dotted) set to `value`.
fn with(path: &str, value: Value) -> Value {
    let mut section = section();
    let mut at = &mut section;
    let (parents, last) = path.rsplit_once('.').map_or(("", path), |(parents, last)| (parents, last));
    for part in parents.split('.').filter(|part| !part.is_empty()) {
        at = &mut at[part];
    }
    at[last] = value;
    section
}

fn spec(harness: Value) -> RunSpec {
    serde_json::from_value(json!({"harness": harness, "image": "node-agent", "prompt": "Fix it"})).unwrap()
}

fn author() -> Author {
    Author::new("ann", ["writers"])
}

#[test]
fn a_section_loads_into_what_a_claude_code_run_gets() {
    let catalog = catalog(section()).unwrap();
    let resolved = catalog.resolve(&spec(json!({"kind": "claudeCode"})), &author()).unwrap();
    let llm = resolved.llm.expect("an LLM for a Claude Code spec");
    let mut image = ResolvedImage::new("registry.example.com/agents/door@sha256:9b1d", Pull::IfMissing);
    image.runtime = Some("runsc".into());
    assert_eq!(llm.image, image);
    assert_eq!((llm.upstream.as_str(), llm.key_secret.as_str()), ("https://api.anthropic.com", "anthropic-key"));
    assert_eq!(llm.egress_network, "agents-egress");
    let opus = ModelPrices::new(5_000_000, 25_000_000, 6_250_000, 10_000_000, 500_000, 10_000, 1_000_000);
    assert_eq!(llm.models.get("claude-opus-5-5"), Some(&opus));
    assert_eq!(llm.models.keys().collect::<Vec<_>>(), ["claude-opus-5-5"], "the run's model, and no other");
    assert!(llm.keep_thoughts, "the default");
    assert_eq!(llm.betas, ["claude-code-20250219", "interleaved-thinking-2025-05-14"]);
    assert_eq!(llm.budget, 20_000_000, "micro-dollars");
    assert_eq!(llm.door_limits, DoorLimits::new(500, 512 * MIB), "the default limits");
    assert_eq!(llm.model, "claude-opus-5-5", "the default model");

    let haiku = spec(json!({"kind": "claudeCode", "model": "claude-haiku-5-5"}));
    let resolved = catalog.resolve(&haiku, &author()).unwrap();
    assert_eq!(resolved.llm.as_ref().map(|llm| llm.model.as_str()), Some("claude-haiku-5-5"));
    assert_eq!(resolved.llm.unwrap().models.into_keys().collect::<Vec<_>>(), ["claude-haiku-5-5"]);

    let command = catalog.resolve(&spec(json!({"kind": "command", "argv": ["true"]})), &author()).unwrap();
    assert_eq!(command.llm, None, "a command spec gets no LLM");
}

/// Scenario: A spec that names more models. The run gets their prices beside its own model's, each once; one that the
/// catalog does not price is refused, and so for a host that builds the section itself.
#[test]
fn a_run_gets_the_models_its_spec_names() {
    let catalog = catalog(section()).unwrap();
    let both = json!({"kind": "claudeCode", "models": ["claude-haiku-5-5", "claude-opus-5-5", "claude-haiku-5-5"]});
    let llm = catalog.resolve(&spec(both), &author()).unwrap().llm.unwrap();
    assert_eq!(llm.model, "claude-opus-5-5");
    assert_eq!(llm.models.keys().collect::<Vec<_>>(), ["claude-haiku-5-5", "claude-opus-5-5"]);

    let other = spec(json!({"kind": "claudeCode", "models": ["claude-haiku-5-5", "haiku"]}));
    let refusal = catalog.resolve(&other, &author()).unwrap_err();
    assert_eq!(
        (refusal.rule.as_str(), refusal.message.as_str()),
        ("llm.model", "model \"haiku\": not one of the catalog's models")
    );

    let (door, config) = (catalog.config().door.as_ref().unwrap(), catalog.config().llm.as_ref().unwrap());
    let own = || ResolvedLlm::new(door, config, "claude-opus-5-5", None).unwrap();
    assert_eq!(own().models(config, ["claude-haiku-5-5"]).unwrap(), llm);
    let error = own().models(config, ["haiku"]).unwrap_err();
    assert!(error.message.contains("\"haiku\": not one of the priced models"), "{error}");
}

/// Scenario: A catalog that keeps no thoughts. Its runs keep none; the choice is saved only when it is not the default.
#[test]
fn a_catalog_can_keep_no_thoughts() {
    let claude_code = spec(json!({"kind": "claudeCode"}));
    let kept = catalog(section()).unwrap().resolve(&claude_code, &author()).unwrap().llm.unwrap();
    assert_eq!(serde_json::to_value(&kept).unwrap().get("keepThoughts"), None);
    let none = catalog(with("keepThoughts", json!(false))).unwrap();
    let llm = none.resolve(&claude_code, &author()).unwrap().llm.unwrap();
    assert!(!llm.keep_thoughts);
    let saved = serde_json::to_value(&llm).unwrap();
    assert_eq!(saved["keepThoughts"], false);
    assert_eq!(serde_json::from_value::<ResolvedLlm>(saved).unwrap(), llm);
}

/// Scenario: A command spec. With an egress profile it gets the section for its door, resolved as a `claudeCode` spec
/// that names no model or budget; without one it gets none.
#[test]
fn a_command_spec_with_a_profile_gets_the_section_for_its_door() {
    let mut config = config(section());
    config["egress"] = json!({"osv": {"hosts": [{"host": "api.osv.dev"}]}});
    let catalog = Catalog::new(serde_json::from_value(config).unwrap()).unwrap();
    let mut with_profile = spec(json!({"kind": "command", "argv": ["osv-scanner"]}));
    with_profile.egress = Some("osv".into());
    let llm = catalog.resolve(&with_profile, &author()).unwrap().llm.expect("the section, for the door");
    let claude_code = catalog.resolve(&spec(json!({"kind": "claudeCode"})), &author()).unwrap().llm.unwrap();
    assert_eq!(llm, claude_code, "as a claudeCode spec without a model or budget");
    assert_eq!((llm.model.as_str(), llm.budget), ("claude-opus-5-5", 20_000_000), "the defaults");
    let without = catalog.resolve(&spec(json!({"kind": "command", "argv": ["true"]})), &author()).unwrap();
    assert_eq!(without.llm, None);
}

/// Scenario: A catalog without an LLM. A command spec with a profile gets its door's settings, and no LLM with them; a
/// Claude Code spec gets nothing, which the run refuses.
#[test]
fn a_door_section_alone_serves_a_command_spec() {
    let mut config = config(Value::Null);
    config.as_object_mut().unwrap().remove("llm");
    config["door"]["limits"] = json!({"cpuMillis": 250});
    config["egress"] = json!({"osv": {"hosts": [{"host": "api.osv.dev"}]}});
    let catalog = Catalog::new(serde_json::from_value(config).unwrap()).unwrap();
    let mut with_profile = spec(json!({"kind": "command", "argv": ["osv-scanner"]}));
    with_profile.egress = Some("osv".into());
    let door = catalog.resolve(&with_profile, &author()).unwrap().llm.expect("the door's settings");
    assert_eq!(door.image.reference, "registry.example.com/agents/door@sha256:9b1d");
    assert_eq!(door.image.runtime.as_deref(), Some("runsc"));
    assert_eq!(door.egress_network, "agents-egress");
    assert_eq!(door.door_limits, DoorLimits::new(250, 512 * MIB));
    assert_eq!((door.upstream.as_str(), door.key_secret.as_str(), door.model.as_str()), ("", "", ""), "no LLM");
    assert!(door.models.is_empty() && door.budget == 0);
    assert!(door.check().is_err(), "no Claude Code run's section");
    let claude_code = catalog.resolve(&spec(json!({"kind": "claudeCode"})), &author()).unwrap();
    assert_eq!(claude_code.llm, None, "the run refuses it");
}

/// Scenario: An unlisted model.
#[test]
fn an_unlisted_model_is_refused() {
    let catalog = catalog(section()).unwrap();
    let refusal = catalog.resolve(&spec(json!({"kind": "claudeCode", "model": "opus"})), &author()).unwrap_err();
    assert_eq!(refusal.rule, "llm.model");
    assert!(refusal.message.contains(r#"model "opus""#), "{refusal}");
}

#[test]
fn a_catalog_without_a_section_gives_none() {
    let mut config = config(Value::Null);
    config.as_object_mut().unwrap().remove("llm");
    let catalog = Catalog::new(serde_json::from_value(config).unwrap()).unwrap();
    let resolved = catalog.resolve(&spec(json!({"kind": "claudeCode", "model": "anything"})), &author()).unwrap();
    assert_eq!(resolved.llm, None, "the run refuses it");
}

/// Scenario: A bad LLM section. Each cause fails the catalog, naming it.
#[test]
fn a_bad_section_fails_the_catalog_with_the_cause() {
    let cases = [
        (with("models", json!({})), "prices name no model"),
        (with("models.claude-opus-5-5.contextTokens", json!(0)), "contextTokens 0"),
        (with("budget.default", json!(0)), "budget 0 is not above 0"),
        (with("keySecret", json!("anthropic/key")), r#"keySecret "anthropic/key": not a secret's name"#),
        (with("keySecret", json!("..")), r#"keySecret "..": not a secret's name"#),
        (with("defaultModel", json!("claude-sonnet-5-5")), r#"llm.defaultModel: defaultModel "claude-sonnet-5-5""#),
        (with("upstream", json!("http://api.anthropic.com")), "not https, nor http to a loopback address"),
        (with("upstream", json!("https://api.anthropic.com/?x=1")), "has a query or a fragment"),
        (with("upstream", json!("not a URL")), "is no URL"),
        (with("betas", json!([""])), "betas holds"),
        (with("models.claude-opus-5-5.input", json!(0.000_000_1)), "has more than 6 decimal places"),
        (with("budget.default", json!(20.123_456_7)), "has more than 6 decimal places"),
        (with("models.claude-opus-5-5.output", json!(-1)), "is negative"),
    ];
    for (section, cause) in cases {
        let error = catalog(section.clone()).expect_err(cause);
        assert!(error.contains(cause), "{cause:?} not in {error:?}");
    }
    let cases = [with("models.claude-opus-5-5.input", json!(0.000_001)), with("budget.default", json!(0.000_001))];
    for section in cases {
        catalog(section).expect("6 places are read");
    }
}

/// Scenario: A bad door section. Each cause fails the catalog, naming it, with an LLM section and without one.
#[test]
fn a_bad_door_section_fails_the_catalog_with_the_cause() {
    let image = |reference: &str, runtime: &str| json!({"reference": reference, "runtime": runtime});
    let cases = [
        ("egressNetwork", json!("-egress"), r#"egressNetwork "-egress": not a Docker network's name"#),
        ("egressNetwork", json!("agents egress"), "not a Docker network's name"),
        ("limits", json!({"cpuMillis": 99}), "limits: cpuMillis 99 under the least, 100"),
        ("limits", json!({"memoryBytes": 64 * MIB - 1}), "limits: memoryBytes 67108863 under the least, 67108864"),
        ("image", image("", "runsc"), "empty reference"),
        ("image", image("registry.example.com/agents/door:1", "run sc"), r#"runtime "run sc" is not a runtime name"#),
    ];
    for (key, value, cause) in cases {
        let mut config = config(section());
        config["door"][key] = value;
        let mut without_llm = config.clone();
        without_llm.as_object_mut().unwrap().remove("llm");
        for config in [config, without_llm] {
            let error = Catalog::new(serde_json::from_value(config).unwrap()).expect_err(cause);
            assert_eq!(error.entry, "door");
            assert!(error.message.contains(cause), "{cause:?} not in {error:?}");
        }
    }
}

/// Scenario: The door's keys under `llm`, where they were before 0.41.0. The catalog fails to load from JSON and TOML,
/// saying where each went.
#[test]
fn a_door_key_under_llm_fails_the_catalog_and_says_where_it_moved() {
    let moved = "`image`, `egressNetwork` and `doorLimits` moved from `llm` to the catalog's `door` section, where \
                 `doorLimits` is `limits`";
    let limits = json!({"cpuMillis": 500, "memoryBytes": 512 * MIB});
    for (key, value) in
        [("image", door()["image"].clone()), ("egressNetwork", json!("agents-egress")), ("doorLimits", limits)]
    {
        let error = catalog(with(key, value.clone())).expect_err(key);
        assert!(error.contains(moved), "{key}: {error}");
        let text = toml::to_string(&config(with(key, value))).unwrap();
        let error = toml::from_str::<CatalogConfig>(&text).expect_err(key).to_string();
        assert!(error.contains(moved), "{key}: {error}");
    }
}

/// The hint of a misspelt key under `llm` names the section's keys, and none of the door's that were once there.
#[test]
fn an_unknown_key_under_llm_is_answered_with_the_keys_of_the_section() {
    let expected = "unknown field `upstrem`, expected one of `upstream`, `keySecret`, `keyKind`, `models`, \
                    `defaultModel`, `betas`, `budget`, `serverTools`";
    let error = catalog(with("upstrem", json!("https://api.anthropic.com"))).unwrap_err();
    assert!(error.contains(expected), "{error}");
    for moved in ["`image`", "`egressNetwork`", "`doorLimits`"] {
        assert!(!error.contains(moved), "{moved}: {error}");
    }

    // The door's key names a level deeper are only unknown there.
    let error = catalog(with("models.claude-opus-5-5.image", json!("x"))).unwrap_err();
    assert!(error.contains("unknown field `image`, expected one of `input`"), "{error}");
}

/// A command run's door has no LLM section, so its fault names the door's.
#[test]
fn a_fault_of_the_door_is_not_called_the_llm_sections() {
    let door = DoorConfig::new(ImageConfig::new("registry.example.com/agents/door:1"), "agents egress");
    let error = ResolvedLlm::door_only(&door).unwrap_err().to_string();
    assert!(error.starts_with("the door section: egressNetwork "), "{error}");

    let door = DoorConfig::new(ImageConfig::new("registry.example.com/agents/door:1"), "agents-egress");
    let config = LlmConfig::new("https://api.anthropic.com", "a/b", "claude-opus-5-5", LlmBudget::new(20_000_000));
    let error = ResolvedLlm::new(&door, &config, "claude-opus-5-5", None).unwrap_err().to_string();
    assert!(error.starts_with("the LLM section: keySecret "), "{error}");
}

/// Scenario: An LLM section without a door section. Every Claude Code run has a door, so the catalog fails to load.
#[test]
fn an_llm_section_needs_a_door_section() {
    let mut config = config(section());
    config.as_object_mut().unwrap().remove("door");
    let error = Catalog::new(serde_json::from_value(config).unwrap()).unwrap_err();
    assert_eq!(error.entry, "door");
    assert!(error.message.contains("the LLM section needs it"), "{error}");
}

/// Claude Haiku 5.5's step (Anthropic's price page, 2026-12-13): five times its price past 100,000 tokens of prompt.
fn haiku_step() -> Value {
    json!({"tokens": 100_000, "input": 0.5, "output": 2.5, "cacheWrite5m": 0.625, "cacheWrite1h": 1, "cacheRead": 0.05})
}

/// Scenario: Haiku's step. It reaches what a run gets, in micro-dollars, and survives the journal; a model without
/// one has none, which is not written.
#[test]
fn a_models_step_reaches_the_run() {
    let mut section = with(
        "models.claude-haiku-5-5",
        json!({"input": 0.1, "output": 0.5, "cacheWrite5m": 0.125,
        "cacheWrite1h": 0.2, "cacheRead": 0.01, "serverToolRequest": 0.01, "contextTokens": 1_000_000}),
    );
    section["models"]["claude-haiku-5-5"]["above"] = haiku_step();
    let catalog = catalog(section).unwrap();
    let haiku = spec(json!({"kind": "claudeCode", "model": "claude-haiku-5-5", "models": ["claude-opus-5-5"]}));
    let resolved = catalog.resolve(&haiku, &author()).unwrap();
    let llm = resolved.llm.as_ref().unwrap();
    let step = PriceStep::new(100_000, 500_000, 2_500_000, 625_000, 1_000_000, 50_000);
    let prices = ModelPrices::new(100_000, 500_000, 125_000, 200_000, 10_000, 10_000, 1_000_000).above(step);
    assert_eq!(llm.models["claude-haiku-5-5"], prices);
    assert_eq!(llm.models["claude-opus-5-5"].above, None);
    let saved = serde_json::to_value(llm).unwrap();
    assert_eq!(saved["models"]["claude-haiku-5-5"]["above"]["tokens"], 100_000);
    assert_eq!(saved["models"]["claude-opus-5-5"].get("above"), None, "not written");
    let back: Resolved = serde_json::from_str(&serde_json::to_string(&resolved).unwrap()).unwrap();
    assert_eq!(back, resolved);
}

/// Scenario: A step that is no step. The catalog fails, naming the model and `above`.
#[test]
fn a_step_the_door_refuses_fails_the_catalog() {
    // Twice the section's own [`price`], which every model of `section()` has.
    let step = |field: &str, value: Value| {
        let mut step = json!({"tokens": 100_000, "input": 10, "output": 50, "cacheWrite5m": 12.5, "cacheWrite1h": 20,
            "cacheRead": 1});
        step[field] = value;
        with("models.claude-haiku-5-5.above", step)
    };
    let cases = [
        (step("tokens", json!(0)), "price of claude-haiku-5-5 has above.tokens 0, which is not above 0"),
        (
            step("tokens", json!(1_000_000)),
            "has above.tokens 1000000, which is not above 0 and below its contextTokens",
        ),
        (step("input", json!(4)), "price of claude-haiku-5-5 has above.input 4, lower than its own 5"),
        (step("cacheRead", json!(0.1)), "price of claude-haiku-5-5 has above.cacheRead 0.1, lower than its own 0.5"),
    ];
    for (section, cause) in cases {
        let error = catalog(section).expect_err(cause);
        assert!(error.contains("the door would refuse it") && error.contains(cause), "{cause:?} not in {error:?}");
    }
    let error = catalog(step("input", json!(5.000_000_1))).unwrap_err();
    assert!(error.contains("has more than 6 decimal places"), "{error}");
    // At the model's own prices, a step passes: it never lowers what the door counts.
    let mut same = price();
    same.as_object_mut().unwrap().remove("serverToolRequest");
    same.as_object_mut().unwrap().remove("contextTokens");
    same["tokens"] = json!(100_000);
    catalog(with("models.claude-haiku-5-5.above", same)).expect("a step at the model's own prices");
}

/// A host's own section with a bad step: `ResolvedLlm::new` refuses it by the same check.
#[test]
fn a_hosts_step_through_resolved_llm_new_has_the_same_rule() {
    let door = DoorConfig::new(ImageConfig::new("registry.example.com/agents/door:1"), "agents-egress");
    let mut config =
        LlmConfig::new("https://api.anthropic.com", "anthropic-key", "claude-haiku-5-5", LlmBudget::new(20_000_000));
    let prices = ModelPrices::new(100_000, 500_000, 125_000, 200_000, 10_000, 10_000, 1_000_000);
    config.models.insert(
        "claude-haiku-5-5".into(),
        prices.above(PriceStep::new(0, 500_000, 2_500_000, 625_000, 1_000_000, 50_000)),
    );
    let error = ResolvedLlm::new(&door, &config, "claude-haiku-5-5", None).unwrap_err();
    assert!(error.message.contains("above.tokens 0"), "{error}");
    let step = PriceStep::new(100_000, 50_000, 2_500_000, 625_000, 1_000_000, 50_000);
    config.models.insert("claude-haiku-5-5".into(), prices.above(step));
    let error = ResolvedLlm::new(&door, &config, "claude-haiku-5-5", None).unwrap_err();
    assert!(error.message.contains("above.input 0.05, lower than its own 0.1"), "{error}");
}

/// TOML has `nan` and `inf`, which JSON has not: an amount of either is not a number, and a negative one is negative.
#[test]
fn a_toml_amount_that_is_not_a_number_or_is_negative_fails_by_name() {
    let catalog = |amount: &str| {
        let text = format!(
            r#"
            limits.default = {{ time = "PT30M", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 104857600 }}
            limits.max = {{ time = "PT2H", cpuMillis = 4000, memoryBytes = 8589934592, outputBytes = 1073741824 }}
            [door]
            image = {{ reference = "registry.example.com/agents/door:1" }}
            egressNetwork = "agents-egress"
            [llm]
            upstream = "https://api.anthropic.com"
            keySecret = "anthropic-key"
            defaultModel = "claude-opus-5-5"
            budget = {{ default = 20 }}
            [llm.models.claude-opus-5-5]
            input = {amount}
            output = 25
            cacheWrite5m = 6.25
            cacheWrite1h = 10
            cacheRead = 0.5
            serverToolRequest = 0.01
            contextTokens = 1000000
            "#
        );
        toml::from_str::<CatalogConfig>(&text).map_err(|error| error.to_string())
    };
    for (amount, cause) in
        [("nan", "is not a number"), ("inf", "is not a number"), ("-inf", "is not a number"), ("-5", "is negative")]
    {
        let error = catalog(amount).expect_err(amount);
        assert!(error.contains(&format!("the amount {} {cause}", amount.replace("nan", "NaN"))), "{amount}: {error}");
    }
    assert!(Catalog::new(catalog("5").unwrap()).is_ok());
}

#[test]
fn a_resolved_llm_refuses_a_model_without_a_price() {
    let door: DoorConfig = serde_json::from_value(door()).unwrap();
    let config: LlmConfig = serde_json::from_value(section()).unwrap();
    let error = ResolvedLlm::new(&door, &config, "claude-sonnet-5-5", None).unwrap_err();
    assert!(error.message.contains(r#"model "claude-sonnet-5-5": not one of the priced models"#), "{error}");
    assert!(ResolvedLlm::new(&door, &config, "claude-haiku-5-5", None).is_ok());
}

/// A Claude Code spec that asks the budget `budget`.
fn with_budget(budget: Value) -> RunSpec {
    spec(json!({"kind": "claudeCode", "budget": budget}))
}

/// Scenario: A budget within the maximum. The run's door gets the spec's budget; a spec without one gets the default.
#[test]
fn a_budget_within_the_maximum_is_the_runs() {
    let catalog = catalog(with("budget", json!({"default": 5, "max": 10}))).unwrap();
    let resolved = catalog.resolve(&with_budget(json!(2.5)), &author()).unwrap();
    assert_eq!(resolved.llm.unwrap().budget, 2_500_000);
    for budget in [json!(10), json!(0.000_001)] {
        assert!(catalog.resolve(&with_budget(budget.clone()), &author()).is_ok(), "{budget}");
    }
    let resolved = catalog.resolve(&spec(json!({"kind": "claudeCode"})), &author()).unwrap();
    assert_eq!(resolved.llm.unwrap().budget, 5_000_000, "the default");
    let spec = with_budget(json!(2.5));
    assert_eq!(serde_json::to_value(&spec).unwrap()["harness"], json!({"kind": "claudeCode", "budget": 2.5}));
    let HarnessSpec::ClaudeCode { budget, .. } = spec.harness else { panic!("{:?}", spec.harness) };
    assert_eq!(budget, Some(2_500_000));
}

/// Scenarios: A budget above the maximum, and A budget of 0. Above `max`, above `default` without a `max`, and 0 are
/// refused with `llm.budget`, naming the budget.
#[test]
fn a_budget_of_0_or_above_the_maximum_is_refused() {
    let capped = catalog(with("budget", json!({"default": 5, "max": 10}))).unwrap();
    let uncapped = catalog(section()).unwrap();
    let cases = [
        (&capped, json!(10.000_001), "budget 10.000001: over the LLM budget's max, 10"),
        (&uncapped, json!(20.5), "budget 20.5: over the LLM budget's default, as it has no max, 20"),
        (&capped, json!(0), "budget 0: a run's budget is above 0"),
        (&uncapped, json!(0), "budget 0: a run's budget is above 0"),
    ];
    for (catalog, budget, message) in cases {
        let refusal = catalog.resolve(&with_budget(budget), &author()).unwrap_err();
        assert_eq!((refusal.rule.as_str(), refusal.message.as_str()), ("llm.budget", message));
    }
    assert!(uncapped.resolve(&with_budget(json!(20)), &author()).is_ok(), "the default without a max");
}

/// A spec's budget of more than 6 places, or negative, fails to parse, as the catalog's amounts do.
#[test]
fn a_budget_of_7_places_fails_to_parse() {
    let harness =
        |budget: Value| json!({"harness": {"kind": "claudeCode", "budget": budget}, "image": "i", "prompt": "p"});
    for (budget, cause) in [(json!(2.000_000_1), "has more than 6 decimal places"), (json!(-1), "is negative")] {
        let error = serde_json::from_value::<RunSpec>(harness(budget)).unwrap_err().to_string();
        assert!(error.contains(cause), "{error}");
    }
}

/// Scenario: A maximum below the default. The catalog fails to load, with the cause.
#[test]
fn a_maximum_below_the_default_fails_the_catalog() {
    let error = catalog(with("budget", json!({"default": 20, "max": 19.99}))).unwrap_err();
    assert_eq!(error, "catalog entry llm.budget: max 19.99: under its default, 20");
    assert!(catalog(with("budget", json!({"default": 20, "max": 20}))).is_ok());
}

/// A host's own policy gives the spec's budget through `ResolvedLlm::new`, under the same rule as the catalog's.
#[test]
fn a_hosts_budget_through_resolved_llm_new_has_the_same_rule() {
    let door: DoorConfig = serde_json::from_value(door()).unwrap();
    let mut config: LlmConfig = serde_json::from_value(with("budget", json!({"default": 5, "max": 10}))).unwrap();
    assert_eq!(ResolvedLlm::new(&door, &config, "claude-opus-5-5", Some(7_000_000)).unwrap().budget, 7_000_000);
    assert_eq!(ResolvedLlm::new(&door, &config, "claude-opus-5-5", None).unwrap().budget, 5_000_000);
    for asked in [0, 10_000_001] {
        let error = ResolvedLlm::new(&door, &config, "claude-opus-5-5", Some(asked)).unwrap_err();
        assert!(error.message.starts_with(&format!("budget {}", asked as f64 / 1e6)), "{error}");
    }
    config.budget = LlmBudget::new(5_000_000);
    assert!(ResolvedLlm::new(&door, &config, "claude-opus-5-5", Some(5_000_001)).is_err(), "over the default, no max");
}

/// Scenarios: A subscription's token, and No kind. The section's `keyKind` reaches what a run gets; without one, or
/// in a run saved before 0.39.0, it is `apiKey`, which is not written.
#[test]
fn the_kind_of_key_reaches_the_run() {
    let catalog = catalog(with("keyKind", json!("oauthToken"))).unwrap();
    assert_eq!(catalog.config().llm.as_ref().unwrap().key_kind, KeyKind::OauthToken);
    let llm = catalog.resolve(&spec(json!({"kind": "claudeCode"})), &author()).unwrap().llm.unwrap();
    assert_eq!(llm.key_kind, KeyKind::OauthToken);
    let saved = serde_json::to_value(&llm).unwrap();
    assert_eq!(saved["keyKind"], "oauthToken");
    assert_eq!(serde_json::from_value::<ResolvedLlm>(saved).unwrap(), llm);

    let catalog = self::catalog(section()).unwrap();
    let llm = catalog.resolve(&spec(json!({"kind": "claudeCode"})), &author()).unwrap().llm.unwrap();
    assert_eq!(llm.key_kind, KeyKind::ApiKey);
    let mut saved = serde_json::to_value(&llm).unwrap();
    assert_eq!(saved.get("keyKind"), None, "not written");
    saved["keyKind"] = json!("apiKey");
    assert_eq!(serde_json::from_value::<ResolvedLlm>(saved.clone()).unwrap(), llm);
    // A run saved before 0.39.0 has no `keyKind`: it reads as `apiKey`.
    saved.as_object_mut().unwrap().remove("keyKind");
    assert_eq!(serde_json::from_value::<ResolvedLlm>(saved).unwrap().key_kind, KeyKind::ApiKey);
}

/// Scenario: Another kind. A `keyKind` that is not one fails the catalog, naming the kinds.
#[test]
fn another_kind_of_key_fails_the_catalog_naming_the_kinds() {
    let error = catalog(with("keyKind", json!("password"))).unwrap_err();
    assert!(error.contains("unknown variant `password`, expected `apiKey` or `oauthToken`"), "{error}");
}

#[test]
fn a_host_builds_a_section_in_rust() {
    let door = DoorConfig::new(ImageConfig::new("registry.example.com/agents/door:1"), "agents-egress");
    let mut config =
        LlmConfig::new("https://api.anthropic.com", "anthropic-key", "claude-opus-5-5", LlmBudget::new(20_000_000));
    config.models.insert(
        "claude-opus-5-5".into(),
        ModelPrices::new(5_000_000, 25_000_000, 6_250_000, 10_000_000, 500_000, 10_000, 1_000_000),
    );
    let llm = ResolvedLlm::new(&door, &config, "claude-opus-5-5", None).unwrap();
    assert_eq!(
        serde_json::to_value(&llm).unwrap(),
        json!({
            "image": {"reference": "registry.example.com/agents/door:1", "pull": "ifMissing"},
            "upstream": "https://api.anthropic.com",
            "keySecret": "anthropic-key",
            "egressNetwork": "agents-egress",
            "models": {"claude-opus-5-5": {"input": 5.0, "output": 25.0, "cacheWrite5m": 6.25, "cacheWrite1h": 10.0,
                "cacheRead": 0.5, "serverToolRequest": 0.01, "contextTokens": 1_000_000}},
            "budget": 20.0,
            "doorLimits": {"cpuMillis": 500, "memoryBytes": 512 * MIB},
            "model": "claude-opus-5-5"
        })
    );
}

proptest! {
    /// Scenario: Exact amounts. Every amount of 6 places up to $1,000, written as a decimal in the catalog, is the
    /// same number of micro-dollars after `Resolved`'s trip through the journal's JSON.
    #[test]
    fn every_amount_of_6_places_survives_the_journal(micros in 0u64..=1_000_000_000) {
        let text = format!("{}.{:06}", micros / 1_000_000, micros % 1_000_000);
        let amount: Value = serde_json::from_str(&text).unwrap();
        let mut section = with("models.claude-opus-5-5.cacheRead", amount.clone());
        section["budget"]["default"] = if micros == 0 { json!(1) } else { amount };
        let catalog = catalog(section).unwrap();
        let resolved = catalog.resolve(&spec(json!({"kind": "claudeCode"})), &author()).unwrap();
        prop_assert_eq!(resolved.llm.as_ref().unwrap().models["claude-opus-5-5"].cache_read, micros);
        let journal = serde_json::to_string(&resolved).unwrap();
        let back: Resolved = serde_json::from_str(&journal).unwrap();
        prop_assert_eq!(&back, &resolved);
        let llm = back.llm.unwrap();
        prop_assert_eq!(llm.models["claude-opus-5-5"].cache_read, micros);
        prop_assert_eq!(llm.budget, if micros == 0 { 1_000_000 } else { micros });
        prop_assert!(llm.check().is_ok());
    }
}
