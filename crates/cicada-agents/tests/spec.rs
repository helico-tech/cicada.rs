//! The run spec's JSON and its own check (`specs/agent-spec`, the first requirement).

use std::time::Duration;

use cicada_agents::{Checkout, Effort, HarnessSpec, RunSpec, StoredInput};
use serde_json::{Value, json};

/// The spec of the design, every field set.
fn full() -> Value {
    json!({
        "harness": {"kind": "command", "argv": ["sh", "-c", "make test > /out/report.txt"]},
        "image": "node-agent", "prompt": "Run the tests and report",
        "instructions": {"AGENTS.md": "Be brief."}, "skills": {"review": {"SKILL.md": "Review well."}},
        "inputs": {"task.json": "{\"id\": 7}"}, "mounts": ["mirror"],
        "checkout": {"mount": "mirror", "commit": "4f2a9c1"},
        "limits": {"time": "PT30M", "cpuMillis": 2000, "memoryBytes": 4294967296u64, "outputBytes": 104857600},
        "outputSchema": {"type": "object", "required": ["summary"]}
    })
}

fn spec(value: Value) -> RunSpec {
    serde_json::from_value(value).expect("a spec")
}

/// `full()` with `field` replaced.
fn with(field: &str, value: Value) -> RunSpec {
    let mut json = full();
    json[field] = value;
    spec(json)
}

/// The rule and message of the spec's refusal.
fn refused(spec: &RunSpec) -> (String, String) {
    let refusal = spec.check().expect_err("a refusal");
    (refusal.rule, refusal.message)
}

#[test]
fn a_command_spec_round_trips() {
    let mut built =
        RunSpec::new(HarnessSpec::Command { argv: vec!["make".into(), "test".into()] }, "node-agent", "Test");
    built.inputs.insert("task.json".into(), "{}".into());
    let sample = json!({
        "harness": {"kind": "command", "argv": ["make", "test"]},
        "image": "node-agent", "prompt": "Test", "inputs": {"task.json": "{}"}
    });
    assert_eq!(serde_json::to_value(&built).unwrap(), sample);
    assert_eq!(spec(sample), built);
    assert!(built.check().is_ok());
}

#[test]
fn the_designs_spec_reads_back_and_passes_its_check() {
    let read = spec(full());
    assert_eq!(serde_json::to_value(&read).unwrap(), full());
    assert_eq!(read.limits.time, Some(Duration::from_secs(30 * 60)));
    assert_eq!(read.checkout, Some(Checkout::new("mirror", "4f2a9c1")));
    assert!(read.check().is_ok());
    let claude =
        spec(json!({"harness": {"kind": "claudeCode", "model": "opus", "maxTurns": 20}, "image": "i", "prompt": "p"}));
    assert_eq!(
        claude.harness,
        HarnessSpec::ClaudeCode {
            model: Some("opus".into()),
            max_turns: Some(20),
            budget: None,
            server_tools: Vec::new(),
            effort: None,
            models: Vec::new()
        }
    );
}

/// Scenarios: An effort; a level Claude Code does not take.
#[test]
fn a_claude_code_spec_takes_each_effort_level_and_refuses_another_naming_them() {
    let levels = [
        ("low", Effort::Low),
        ("medium", Effort::Medium),
        ("high", Effort::High),
        ("xhigh", Effort::Xhigh),
        ("max", Effort::Max),
    ];
    for (name, level) in levels {
        let json = json!({"harness": {"kind": "claudeCode", "effort": name}, "image": "i", "prompt": "p"});
        let read = spec(json.clone());
        let HarnessSpec::ClaudeCode { effort, .. } = &read.harness else { panic!("{:?}", read.harness) };
        assert_eq!(*effort, Some(level));
        assert_eq!(serde_json::to_value(&read).unwrap(), json);
        assert!(read.check().is_ok());
    }
    let json = json!({"harness": {"kind": "claudeCode", "effort": "extreme"}, "image": "i", "prompt": "p"});
    let error = serde_json::from_value::<RunSpec>(json).unwrap_err().to_string();
    for (name, _) in levels {
        assert!(error.contains(&format!("`{name}`")), "{error}");
    }
    assert!(error.contains("extreme"), "{error}");
}

#[test]
fn an_unknown_field_fails_to_parse() {
    let mut json = full();
    json["imageRef"] = json!("registry.example.com/x");
    assert!(serde_json::from_value::<RunSpec>(json).is_err());
    let mut json = full();
    json["harness"]["shell"] = json!(true);
    assert!(serde_json::from_value::<RunSpec>(json).is_err());
    let mut json = full();
    json["limits"]["gpus"] = json!(1);
    assert!(serde_json::from_value::<RunSpec>(json).is_err());
}

/// Scenario: A spec that names a runtime. Only the host's catalog names one.
#[test]
fn a_spec_that_names_a_runtime_fails_to_parse() {
    let mut json = full();
    json["runtime"] = json!("runc");
    let error = serde_json::from_value::<RunSpec>(json).unwrap_err();
    assert!(error.to_string().contains("unknown field `runtime`"), "{error}");
}

#[test]
fn bad_names_are_refused_by_their_rule_and_named() {
    let (rule, message) = refused(&with("inputs", json!({"../etc/passwd": "x"})));
    assert_eq!(rule, "input.name");
    assert!(message.starts_with(r#"input "../etc/passwd": "#), "{message}");
    let (rule, message) = refused(&with("inputs", json!({"run.json": "{}"})));
    assert_eq!(rule, "input.reserved");
    assert!(message.contains(r#""run.json""#), "{message}");
    for reserved in ["instructions", "skills"] {
        assert_eq!(refused(&with("inputs", json!({reserved: ""}))).0, "input.reserved");
    }
    let (rule, message) = refused(&with("instructions", json!({"NOTES.txt": "x"})));
    assert_eq!(rule, "instruction.name");
    assert!(message.contains(r#""NOTES.txt""#), "{message}");
    assert_eq!(refused(&with("instructions", json!({"a/b.md": "x"}))).0, "instruction.name");
    assert_eq!(refused(&with("inputs", json!({"": "x"}))).0, "input.name");
    assert_eq!(refused(&with("inputs", json!({"a".repeat(101): "x"}))).0, "input.name");
    assert!(with("inputs", json!({"a".repeat(100): "x", "9.b_c-d": ""})).check().is_ok());
}

#[test]
fn bad_skills_are_refused() {
    let (rule, message) = refused(&with("skills", json!({"my skill": {"SKILL.md": ""}})));
    assert_eq!((rule.as_str(), message.starts_with(r#"skill "my skill""#)), ("skill.name", true), "{message}");
    let (rule, message) = refused(&with("skills", json!({"s": {"SKILL.md": "", "a": "", "a/b": ""}})));
    assert_eq!(rule, "skill.path");
    assert!(message.contains(r#"file "a" is a folder of file "a/b""#), "{message}");
    let (rule, message) = refused(&with("skills", json!({"s": {"README.md": ""}})));
    assert_eq!(rule, "skill.path");
    assert!(message.contains("SKILL.md"), "{message}");
    for path in ["../x", "a//b", "/a", "a/b/c/d/e", "a/./b"] {
        assert_eq!(refused(&with("skills", json!({"s": {"SKILL.md": "", path: ""}}))).0, "skill.path", "{path}");
    }
    assert!(with("skills", json!({"s": {"SKILL.md": "", "a/b/c/d": "", "a/b/e": ""}})).check().is_ok());
}

#[test]
fn too_much_is_refused() {
    let (rule, message) = refused(&with("inputs", json!({"big.txt": "x".repeat(256 * 1024)})));
    assert_eq!(rule, "spec.size");
    assert!(message.contains("262144"), "{message}");
    assert_eq!(refused(&with("inputs", json!({"a\u{0}b": "x"}))).0, "spec.text");
    assert_eq!(refused(&with("prompt", json!("a\u{0}"))).0, "spec.text");
    let mut deep = json!({});
    for _ in 0..39 {
        deep = json!({"items": deep});
    }
    assert_eq!(refused(&with("outputSchema", deep)).0, "spec.depth");
    // The spec, its schema and 30 more: 32.
    let mut deepest = json!({});
    for _ in 0..30 {
        deepest = json!({"not": deepest});
    }
    assert!(with("outputSchema", deepest.clone()).check().is_ok());
    assert_eq!(refused(&with("outputSchema", json!({"not": deepest}))).0, "spec.depth");
}

#[test]
fn a_bad_command_or_checkout_is_refused() {
    let (rule, _) = refused(&with("harness", json!({"kind": "command", "argv": []})));
    assert_eq!(rule, "harness.argv");
    let (rule, message) = refused(&with("checkout", json!({"mount": "mirror", "commit": "xyz"})));
    assert_eq!(rule, "checkout.commit");
    assert!(message.contains(r#""xyz""#), "{message}");
    assert_eq!(refused(&with("checkout", json!({"mount": "mirror", "commit": "4f2a9c"}))).0, "checkout.commit");
    assert_eq!(refused(&with("checkout", json!({"mount": "mirror", "commit": "a".repeat(65)}))).0, "checkout.commit");
    assert!(with("checkout", json!({"mount": "mirror", "commit": "A".repeat(64)})).check().is_ok());
    let (rule, message) = refused(&with("checkout", json!({"mount": "other", "commit": "4f2a9c1"})));
    assert_eq!(rule, "checkout.mount");
    assert!(message.contains(r#""other""#), "{message}");
}

#[test]
fn a_schema_that_does_not_compile_is_refused() {
    assert_eq!(refused(&with("outputSchema", json!({"type": 7}))).0, "schema.invalid");
    let remote = json!({"$ref": "https://example.com/schema.json"});
    assert_eq!(refused(&with("outputSchema", remote)).0, "schema.invalid");
    assert!(with("outputSchema", json!({"type": "string", "format": "nonsense"})).check().is_ok());
}

#[test]
fn the_first_refusal_in_order_is_answered() {
    let mut json = full();
    json["harness"] = json!({"kind": "command", "argv": []});
    json["inputs"] = json!({"../x": ""});
    json["outputSchema"] = json!({"type": 7});
    assert_eq!(refused(&spec(json.clone())).0, "input.name");
    json["prompt"] = json!("\u{0}");
    assert_eq!(refused(&spec(json)).0, "spec.text");
}

/// Scenario: Changes without a checkout.
#[test]
fn changes_without_a_checkout_are_refused_before_the_schema() {
    let mut json = full();
    json["changes"] = json!(true);
    let asks = spec(json.clone());
    assert!(asks.changes && asks.check().is_ok());
    assert_eq!(serde_json::to_value(&asks).unwrap(), json, "true is written");
    assert!(!serde_json::to_value(spec(full())).unwrap().as_object().unwrap().contains_key("changes"), "false is not");
    json.as_object_mut().unwrap().remove("checkout");
    let (rule, message) = refused(&spec(json.clone()));
    assert_eq!(rule, "changes.checkout");
    assert!(message.contains("no checkout"), "{message}");
    json["outputSchema"] = json!({"type": 7});
    assert_eq!(refused(&spec(json.clone())).0, "changes.checkout", "before schema.invalid");
    json["checkout"] = json!({"mount": "other", "commit": "4f2a9c1"});
    assert_eq!(refused(&spec(json)).0, "checkout.mount", "after checkout.mount");
}

/// Scenario: A command run with a profile. The spec's own check lets it pass, as its run gets a door without the LLM
/// (sandbox-door-command); a bad profile name is still `egress.name`, and a `claudeCode` spec with the profile passes.
#[test]
fn a_command_spec_with_a_profile_passes_its_own_check() {
    assert!(with("egress", json!("registries")).check().is_ok());
    assert_eq!(refused(&with("egress", json!("a b"))).0, "egress.name");
    let mut json = full();
    json["egress"] = json!("registries");
    json["changes"] = json!(true);
    json.as_object_mut().unwrap().remove("checkout");
    assert_eq!(refused(&spec(json)).0, "changes.checkout");
    let mut json = full();
    json["harness"] = json!({"kind": "claudeCode"});
    json["egress"] = json!("registries");
    assert!(spec(json).check().is_ok());
}

/// A spec's egress profile round-trips, is left out when none, and a bad name is refused after `checkout.mount` and
/// before `changes.checkout`.
#[test]
fn an_egress_profile_round_trips_and_a_bad_name_is_refused() {
    let mut json = full();
    json["harness"] = json!({"kind": "claudeCode"});
    json["egress"] = json!("registries");
    let named = spec(json.clone());
    assert_eq!(named.egress.as_deref(), Some("registries"));
    assert!(named.check().is_ok());
    assert_eq!(serde_json::to_value(&named).unwrap(), json);
    let none = spec(full());
    assert_eq!(none.egress, None);
    assert!(!serde_json::to_value(&none).unwrap().as_object().unwrap().contains_key("egress"), "left out when none");

    let (rule, message) = refused(&with("egress", json!("../hosts")));
    assert_eq!(rule, "egress.name");
    assert!(message.starts_with(r#"egress profile "../hosts": "#), "{message}");
    assert_eq!(refused(&with("egress", json!(""))).0, "egress.name");
    let mut json = full();
    json["egress"] = json!("a b");
    json["changes"] = json!(true);
    json.as_object_mut().unwrap().remove("checkout");
    assert_eq!(refused(&spec(json.clone())).0, "egress.name", "before changes.checkout");
    json["checkout"] = json!({"mount": "other", "commit": "4f2a9c1"});
    assert_eq!(refused(&spec(json)).0, "checkout.mount", "after checkout.mount");
}

/// `full()` with the stored inputs `stored`.
fn stored(stored: Value) -> RunSpec {
    with("storedInputs", stored)
}

#[test]
fn stored_inputs_round_trip() {
    let mut built = RunSpec::new(HarnessSpec::Command { argv: vec!["make".into()] }, "node-agent", "Test");
    built.stored_inputs.insert("prev.json".into(), StoredInput::new("agent-3f2a", "result.json"));
    let sample = json!({
        "harness": {"kind": "command", "argv": ["make"]}, "image": "node-agent", "prompt": "Test",
        "storedInputs": {"prev.json": {"outputs": "agent-3f2a", "path": "result.json"}}
    });
    assert_eq!(serde_json::to_value(&built).unwrap(), sample);
    assert_eq!(spec(sample), built);
    assert!(built.check().is_ok());
    let unknown = json!({"harness": {"kind": "command", "argv": ["make"]}, "image": "i", "prompt": "p",
        "storedInputs": {"a": {"outputs": "agent-1", "path": "a", "owner": "ann"}}});
    assert!(serde_json::from_value::<RunSpec>(unknown).is_err());
}

/// Scenario: A stored input that names an input twice.
#[test]
fn a_stored_input_that_names_an_input_twice() {
    let mut json = full();
    json["inputs"] = json!({"task.json": "{}"});
    json["storedInputs"] = json!({"task.json": {"outputs": "agent-1", "path": "result.json"}});
    let (rule, message) = refused(&spec(json));
    assert_eq!(rule, "input.name");
    assert!(message.starts_with(r#"stored input "task.json": also one of"#), "{message}");
}

/// Scenario: A path that leaves /out; and the other refusals of a stored input.
#[test]
fn a_bad_stored_input_is_refused_by_its_rule() {
    let (rule, message) = refused(&stored(json!({"a": {"outputs": "agent-1", "path": "../secret"}})));
    assert_eq!(rule, "input.path");
    assert!(message.contains(r#"path "../secret""#), "{message}");
    for path in ["", "/etc/passwd", "a//b", "a/./b", "a/", "a/b/c/d/e/f/g/h/i", ".hidden"] {
        assert_eq!(refused(&stored(json!({"a": {"outputs": "agent-1", "path": path}}))).0, "input.path", "{path}");
    }
    assert!(stored(json!({"a": {"outputs": "agent-1", "path": "a/b/c/d/e/f/g/h"}})).check().is_ok());
    let long = "a".repeat(201);
    for outputs in ["", "../agent-1", "agent/1", ".agent", long.as_str()] {
        let (rule, _) = refused(&stored(json!({"a": {"outputs": outputs, "path": "a"}})));
        assert_eq!(rule, "input.outputs", "{outputs}");
    }
    assert_eq!(refused(&stored(json!({"a b": {"outputs": "agent-1", "path": "a"}}))).0, "input.name");
    assert_eq!(refused(&stored(json!({"run.json": {"outputs": "agent-1", "path": "a"}}))).0, "input.reserved");
    let sixteen: serde_json::Map<String, Value> =
        (0..16).map(|n| (format!("in{n}"), json!({"outputs": "agent-1", "path": "a"}))).collect();
    assert!(stored(Value::Object(sixteen.clone())).check().is_ok());
    let mut seventeen = sixteen;
    seventeen.insert("in16".into(), json!({"outputs": "agent-1", "path": "a"}));
    let (rule, message) = refused(&stored(Value::Object(seventeen)));
    assert_eq!((rule.as_str(), message.as_str()), ("input.count", "the spec has 17 stored inputs, over 16"));
}
