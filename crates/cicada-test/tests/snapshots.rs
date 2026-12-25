//! Contract snapshots and state samples.

use cicada::actor::contract_of;
use cicada::contract::{Contract, canonical_json};
use cicada::prelude::*;
use cicada_test::{check_contracts, check_state_decodes, describe_changes, record_state_sample, version_problem};
use serde::{Deserialize, Serialize};

macro_rules! actor_ref {
    ($name:ident, $type_name:literal, $msg:ty) => {
        #[derive(Debug, Clone, Serialize, Deserialize)]
        struct $name {
            id: String,
        }
        impl ActorRef for $name {
            const TYPE: &'static str = $type_name;
            type Message = $msg;
        }
    };
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum SnapV1Msg {
    Ping { n: i32 },
    Reset,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum SnapV2Msg {
    Ping { n: i32, note: String },
    Pong,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct SnapStateV1 {
    #[serde(default)]
    count: i32,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct SnapStateV2 {
    #[serde(default)]
    count: i64,
}

actor_ref!(SnapV1, "snap", SnapV1Msg);
actor_ref!(SnapV2, "snap", SnapV2Msg);

macro_rules! actor {
    ($name:ident, $ref:ty, $state:ty, $msg:ty) => {
        struct $name;
        impl Actor for $name {
            type Ref = $ref;
            type State = $state;
            async fn handle(&self, _: &mut Turn<Self>, _: $msg) -> HandlerResult {
                Ok(())
            }
        }
    };
}

actor!(V1, SnapV1, SnapStateV1, SnapV1Msg);
actor!(V2, SnapV2, SnapStateV2, SnapV2Msg);
actor!(EmptyV1, SnapV1, NoState, SnapV1Msg);

/// `V2` with its version raised to 2.
struct V2Raised;
impl Actor for V2Raised {
    type Ref = SnapV2;
    type State = SnapStateV2;
    const VERSION: u32 = 2;
    async fn handle(&self, _: &mut Turn<Self>, _: SnapV2Msg) -> HandlerResult {
        Ok(())
    }
}

fn v1() -> Contract {
    contract_of::<V1>().unwrap()
}

#[test]
fn a_missing_snapshot_is_written_then_matches() {
    let dir = tempfile::tempdir().unwrap();
    check_contracts(dir.path(), &[v1()], false).unwrap();
    let file = dir.path().join("snap.json");
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(Contract::from_json(&serde_json::from_str(&text).unwrap()).unwrap(), v1());
    assert!(text.lines().count() > 3, "pretty printed");
    check_contracts(dir.path(), &[v1()], false).unwrap();
}

#[test]
fn formatting_does_not_matter() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("snap.json"), canonical_json(&v1().to_json())).unwrap();
    check_contracts(dir.path(), &[v1()], false).unwrap();
}

/// Scenario: A contract snapshot of an earlier version.
#[test]
fn a_snapshot_of_an_earlier_version_with_key_fields_still_passes() {
    let dir = tempfile::tempdir().unwrap();
    let mut earlier = v1().to_json();
    earlier["key"] = serde_json::json!(["tenant"]);
    std::fs::write(dir.path().join("snap.json"), serde_json::to_string_pretty(&earlier).unwrap()).unwrap();
    check_contracts(dir.path(), &[v1()], false).unwrap();
}

#[test]
fn a_changed_contract_fails_naming_every_change() {
    let dir = tempfile::tempdir().unwrap();
    check_contracts(dir.path(), &[v1()], false).unwrap();
    let text = check_contracts(dir.path(), &[contract_of::<V2Raised>().unwrap()], false).unwrap_err();
    for expected in [
        "snap",
        "- state schema changed",
        "- version 1 -> 2",
        "- message type added: Pong",
        "- message type removed: Reset",
        "- message type changed: Ping",
        "CICADA_UPDATE_CONTRACTS=true",
    ] {
        assert!(text.contains(expected), "{expected} in {text}");
    }
}

/// A first state (ADR 0118) that is added, removed or changed is a line of its own, with and without a raised version.
#[test]
fn a_changed_first_state_is_named() {
    let with = |total: Option<i32>| v1().with_create_on_send(total.map(|count| serde_json::json!({ "count": count })));
    for (old, new, line) in [
        (with(None), with(Some(0)), "first state (create_on_send) added"),
        (with(Some(0)), with(None), "first state (create_on_send) removed"),
        (with(Some(0)), with(Some(1)), "first state (create_on_send) changed"),
    ] {
        assert_eq!(describe_changes(&old, &new), [line]);
        assert_eq!(describe_changes(&old, &new.clone().versioned(2, 0)), [line, "version 1 -> 2"]);
        let dir = tempfile::tempdir().unwrap();
        check_contracts(dir.path(), &[old], false).unwrap();
        let text = check_contracts(dir.path(), &[new], false).unwrap_err();
        assert!(text.contains("raise VERSION to 2") && text.contains(&format!("- {line}")), "{text}");
    }
    assert_eq!(describe_changes(&with(Some(0)), &with(Some(0)).versioned(2, 0)), ["version 1 -> 2"]);
}

/// The snapshot in `dir` of the type `snap`, as text.
fn snapshot(dir: &tempfile::TempDir) -> String {
    std::fs::read_to_string(dir.path().join("snap.json")).unwrap()
}

/// A description is not in the hash: a changed one passes, so a new text in a doc comment fails no build, and an update
/// writes it.
#[test]
fn a_changed_description_passes_and_is_written_in_update_mode() {
    let dir = tempfile::tempdir().unwrap();
    check_contracts(dir.path(), &[v1()], false).unwrap();
    let current = snapshot(&dir);
    let mut json: serde_json::Value = serde_json::from_str(&current).unwrap();
    json["state"]["description"] = serde_json::json!("An older text.");
    let old = serde_json::to_string_pretty(&json).unwrap() + "\n";
    assert_eq!(Contract::from_json(&json).unwrap().hash(), v1().hash());
    std::fs::write(dir.path().join("snap.json"), &old).unwrap();

    check_contracts(dir.path(), &[v1()], false).unwrap();
    assert_eq!(snapshot(&dir), old, "a check writes nothing");
    check_contracts(dir.path(), &[v1()], true).unwrap();
    assert_eq!(snapshot(&dir), current);
}

/// Scenario: A changed contract with the same version.
#[test]
fn a_changed_contract_with_the_same_version_fails_also_in_update_mode_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    check_contracts(dir.path(), &[v1()], false).unwrap();
    let before = snapshot(&dir);
    let v2 = contract_of::<V2>().unwrap();
    let sentence = "snap: the contract changed and its version did not; raise VERSION to 2, or give the type a new \
                    name (delete the snapshot to record a new type)";
    for update in [false, true] {
        let text = check_contracts(dir.path(), std::slice::from_ref(&v2), update).unwrap_err();
        assert!(text.contains(sentence), "{text}");
        assert!(text.contains("- state schema changed"), "{text}");
        assert!(!text.contains("CICADA_UPDATE_CONTRACTS"), "{text}");
        assert_eq!(snapshot(&dir), before, "update {update}");
    }
}

/// Scenario: A raised version.
#[test]
fn a_raised_version_is_recorded_only_in_update_mode() {
    let dir = tempfile::tempdir().unwrap();
    check_contracts(dir.path(), &[v1()], false).unwrap();
    let raised = contract_of::<V2Raised>().unwrap();
    assert_eq!((raised.version(), raised.base_version()), (2, 0));
    let text = check_contracts(dir.path(), std::slice::from_ref(&raised), false).unwrap_err();
    assert!(
        text.contains("snap: the contract changed with version 2; run with CICADA_UPDATE_CONTRACTS=true to record it"),
        "{text}"
    );
    check_contracts(dir.path(), std::slice::from_ref(&raised), true).unwrap();
    assert!(snapshot(&dir).contains("\"version\": 2"), "{}", snapshot(&dir));
    check_contracts(dir.path(), &[raised], false).unwrap();
}

/// Scenario: A lower version.
#[test]
fn a_lower_version_fails_also_in_update_mode() {
    let dir = tempfile::tempdir().unwrap();
    check_contracts(dir.path(), &[contract_of::<V2Raised>().unwrap()], false).unwrap();
    let before = snapshot(&dir);
    for update in [false, true] {
        let text = check_contracts(dir.path(), &[contract_of::<V2>().unwrap()], update).unwrap_err();
        assert!(
            text.contains(
                "snap: the contract went from version 2 and base version 0 to version 1 and base version 0; neither \
                 number may go down"
            ),
            "{text}"
        );
        assert_eq!(snapshot(&dir), before, "update {update}");
    }
}

/// Scenario: One number higher and one lower.
#[test]
fn one_number_higher_and_one_lower_fails_naming_both_pairs() {
    let dir = tempfile::tempdir().unwrap();
    check_contracts(dir.path(), &[v1().versioned(1, 1)], false).unwrap();
    let before = snapshot(&dir);
    for update in [false, true] {
        let text = check_contracts(dir.path(), &[v1().versioned(2, 0)], update).unwrap_err();
        assert!(
            text.contains("from version 1 and base version 1 to version 2 and base version 0; neither number"),
            "{text}"
        );
        assert_eq!(snapshot(&dir), before, "update {update}");
    }
}

#[test]
fn a_raised_base_version_is_named_and_recorded() {
    let dir = tempfile::tempdir().unwrap();
    check_contracts(dir.path(), &[v1()], false).unwrap();
    let text = check_contracts(dir.path(), &[v1().versioned(1, 1)], false).unwrap_err();
    assert!(text.contains("the contract changed with version 1 and base version 1; run with"), "{text}");
    assert!(text.contains("- base version 0 -> 1") && !text.contains("hash changed"), "a raise only: {text}");
    check_contracts(dir.path(), &[v1().versioned(1, 1)], true).unwrap();
    assert!(snapshot(&dir).contains("\"baseVersion\": 1"), "{}", snapshot(&dir));
}

/// A snapshot written before versions existed reads as version 1 and base version 0.
#[test]
fn a_snapshot_without_version_fields_reads_as_version_1_and_base_0() {
    let dir = tempfile::tempdir().unwrap();
    let json = v1().to_json();
    assert!(json.get("version").is_none() && json.get("baseVersion").is_none(), "{json}");
    std::fs::write(dir.path().join("snap.json"), serde_json::to_string_pretty(&json).unwrap()).unwrap();
    check_contracts(dir.path(), &[v1()], false).unwrap();
    let text = check_contracts(dir.path(), &[contract_of::<V2>().unwrap()], true).unwrap_err();
    assert!(text.contains("raise VERSION to 2"), "{text}");
    check_contracts(dir.path(), &[contract_of::<V2Raised>().unwrap()], true).unwrap();
}

#[test]
fn version_problem_follows_the_rule() {
    let (v1, v2) = (v1(), contract_of::<V2>().unwrap());
    assert_eq!(version_problem(&v1, &v1), None, "an equal hash");
    assert_eq!(version_problem(&v1, &v1.clone().versioned(1, 0)), None, "the defaults");
    assert!(version_problem(&v1, &v2).unwrap().contains("raise VERSION to 2"));
    assert!(!version_problem(&v1, &v2).unwrap().contains("snapshot"), "also for references and fixtures");
    assert!(version_problem(&v1.clone().versioned(7, 0), &v2.clone().versioned(7, 0)).unwrap().contains("to 8"));
    assert_eq!(version_problem(&v1, &v2.clone().versioned(2, 0)), None, "a raise");
    assert_eq!(version_problem(&v1, &v2.clone().versioned(1, 1)), None, "a raised base");
    assert_eq!(version_problem(&v1, &v1.clone().versioned(2, 0)), None, "only the version raised");
    assert!(version_problem(&v1.clone().versioned(2, 0), &v2).unwrap().contains("may go down"));
    assert!(version_problem(&v1.clone().versioned(1, 1), &v2.clone().versioned(2, 0)).unwrap().contains("go down"));
}

#[test]
fn a_type_that_now_keeps_no_data_has_a_changed_state_schema() {
    let dir = tempfile::tempdir().unwrap();
    check_contracts(dir.path(), &[v1()], false).unwrap();
    let text = check_contracts(dir.path(), &[contract_of::<EmptyV1>().unwrap()], false).unwrap_err();
    assert!(text.contains("- state schema changed"), "{text}");
}

#[test]
fn update_mode_rewrites_a_snapshot_of_a_raised_version() {
    let dir = tempfile::tempdir().unwrap();
    let v2 = contract_of::<V2Raised>().unwrap();
    check_contracts(dir.path(), &[v1()], false).unwrap();
    check_contracts(dir.path(), std::slice::from_ref(&v2), true).unwrap();
    check_contracts(dir.path(), &[v2], false).unwrap();
    assert!(check_contracts(dir.path(), &[v1()], true).is_err(), "back to version 1");
}

#[test]
fn a_snapshot_that_is_not_a_contract_fails() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("snap.json"), r#"{"nope": true}"#).unwrap();
    assert!(check_contracts(dir.path(), &[v1()], false).is_err());
}

#[test]
#[should_panic(expected = "share the snapshot file")]
fn two_contracts_for_one_type_name_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let _ = check_contracts(dir.path(), &[v1(), contract_of::<V2>().unwrap()], false);
}

// ---- state samples ----

#[derive(Debug, Serialize, Deserialize)]
struct AddedWithDefault {
    #[serde(default)]
    count: i32,
    #[serde(default = "none")]
    label: String,
}

fn none() -> String {
    "none".into()
}

#[derive(Debug, Serialize, Deserialize)]
#[allow(dead_code)]
struct AddedRequired {
    #[serde(default)]
    count: i32,
    label: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[allow(dead_code)]
struct Renamed {
    total: i32,
}

#[test]
fn a_recorded_sample_decodes_and_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    assert!(record_state_sample(dir.path(), "v1", &SnapStateV1 { count: 3 }));
    assert!(!record_state_sample(dir.path(), "v1", &SnapStateV1 { count: 4 }));
    assert!(std::fs::read_to_string(dir.path().join("v1.json")).unwrap().contains('3'));
    check_state_decodes::<SnapStateV1>(dir.path()).unwrap();
}

#[test]
fn an_additive_change_with_a_default_keeps_old_samples_readable_unknown_keys_are_ignored() {
    let dir = tempfile::tempdir().unwrap();
    record_state_sample(dir.path(), "v1", &SnapStateV1 { count: 3 });
    std::fs::write(dir.path().join("extra.json"), r#"{"count": 1, "removedLater": true}"#).unwrap();
    check_state_decodes::<AddedWithDefault>(dir.path()).unwrap();
}

#[test]
fn a_new_required_property_or_a_rename_fails_naming_the_sample() {
    let dir = tempfile::tempdir().unwrap();
    record_state_sample(dir.path(), "v1", &SnapStateV1 { count: 3 });
    let required = check_state_decodes::<AddedRequired>(dir.path()).unwrap_err();
    assert!(required.contains("  - v1.json: "), "{required}");
    assert!(required.contains("label"), "{required}");
    let renamed = check_state_decodes::<Renamed>(dir.path()).unwrap_err();
    assert!(renamed.contains("v1.json"), "{renamed}");
}

#[test]
fn no_samples_is_a_failure_not_a_pass() {
    let dir = tempfile::tempdir().unwrap();
    assert!(check_state_decodes::<SnapStateV1>(dir.path()).is_err());
    assert!(check_state_decodes::<SnapStateV1>(&dir.path().join("missing")).is_err());
}

#[test]
fn odd_sample_names_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let result = std::panic::catch_unwind(|| record_state_sample(dir.path(), "../escape", &SnapStateV1::default()));
    assert!(result.is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
