//! The wire formats of the thirteen ready-made actors (ADR 0028): their contracts against the references in
//! `docs/reference/contracts`, the JSON their messages and states are written as, and sample checks for what the
//! helpers and the actors write: both the registered schemas and the decoders take it (ADR 0026). And the wire format
//! of a flow (ADR 0031, ADR 0044): a test flow's contract, whose type name its host chooses, pinned in `tests/contracts`,
//! with the step, sleep, send and wait entries of its journals, its replies, its four statuses and its three messages.
//! And the row of the list of flow runs, `cicada.flow-runs`, pinned with its version in `tests/contracts`.

mod common;

use std::path::{Path, PathBuf};

use cicada::actor::contract_of;
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::projection::Projection;
use cicada::{Failed, FailureCause, StopCause, Stopped, WatchTarget};
use cicada_actors::Job as GraphJob;
use cicada_actors::{
    Batcher, BatcherActor, BatcherMsg, BatcherState, Child, DeadLetters, DeadLettersActor, DeadLettersMsg,
    DeadLettersState, Debouncer, DebouncerActor, DebouncerMsg, DebouncerState, Event, EventActor, EventMsg, EventState,
    Flow, FlowActor, FlowMsg, FlowRun, FlowRunRow, FlowRuns, FlowState, FlowStatus, HeartbeatStatus, HeartbeatWatch,
    HeartbeatWatchActor, HeartbeatWatchMsg, HeartbeatWatchState, JobCancel, JobGraph, JobGraphActor, JobGraphEnd,
    JobGraphMsg, JobGraphState, JobOutcome, JobStart, JournalEntry, NodeDown, NodeDownMonitor, NodeDownMonitorActor,
    NodeDownMonitorMsg, NodeDownMonitorState, NodeReadError, NodeSnapshot, NodeSnapshotSource, PermitNotice,
    PermitNoticeKind, Permits, PermitsActor, PermitsMsg, PermitsState, Placement, PlacementActor, PlacementAnswer,
    PlacementAnswerKind, PlacementMsg, PlacementNotice, PlacementNoticeKind, PlacementRefusal, PlacementState,
    RateLimiter, RateLimiterActor, RateLimiterMsg, RateLimiterState, ReplyTo, Schedule, Scheduler, SchedulerActor,
    SchedulerMsg, SchedulerState, StoredMessage, Supervisor, SupervisorActor, SupervisorMsg, SupervisorState, Topic,
    TopicActor, TopicMsg, TopicState,
};
use cicada_axum::{assert_message_sample, assert_state_sample};
use cicada_test::{TestActors, UPDATE_CONTRACTS_ENV, describe_changes, version_problem};
use common::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The references of the contracts: what a host depends on, so they live with the other references of the docs.
fn contracts_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/reference/contracts")
}

/// `value` with the keys of every object sorted, so that the text of a reference does not follow the order of a map.
fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&o[k]))).collect::<Map<_, _>>())
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// The text of the reference of `contract`: its JSON as `GET /types` serves it, pretty and with sorted keys.
fn reference_text(contract: &Contract) -> String {
    serde_json::to_string_pretty(&sorted(&contract.to_json())).unwrap() + "\n"
}

/// Compares each contract with its reference in `dir` as text, descriptions included, unlike
/// `cicada_test::assert_contracts_match`, which compares hashes and so leaves a reworded doc comment out. With
/// `update`, a reference that differs, or is missing, is written instead, except a changed contract whose versions were
/// not raised (`cicada_test::version_problem`): that fails also with `update` and leaves the reference as it was. The
/// error names each type and what changed in its contract.
fn check_references(dir: &Path, contracts: &[Contract], update: bool) -> Result<(), String> {
    let mut problems = Vec::new();
    let mut recordable = false;
    for contract in contracts {
        let file = dir.join(format!("{}.json", contract.type_name()));
        let current = reference_text(contract);
        let recorded = std::fs::read_to_string(&file).ok();
        if recorded.as_deref() == Some(current.as_str()) {
            continue;
        }
        let old = recorded
            .as_deref()
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .and_then(|json| Contract::from_json(&json).ok());
        let refused = old.as_ref().and_then(|old| version_problem(old, contract));
        if update && refused.is_none() {
            std::fs::write(&file, &current).map_err(|e| format!("Cannot write {}: {e}", file.display()))?;
            continue;
        }
        let changes = match recorded.as_deref().map(serde_json::from_str::<Value>) {
            None => vec!["the reference is missing".to_owned()],
            Some(Err(e)) => vec![format!("the reference is not JSON: {e}")],
            Some(Ok(json)) => match Contract::from_json(&json) {
                Err(e) => vec![format!("the reference is not a contract: {e}")],
                Ok(old) if old.hash() == contract.hash() => vec!["a description (doc comment) changed".to_owned()],
                Ok(old) => describe_changes(&old, contract),
            },
        };
        let lines: Vec<String> = changes.iter().map(|c| format!("  - {c}")).collect();
        let head = match refused {
            Some(sentence) => sentence,
            None => {
                recordable = true;
                contract.type_name().to_string()
            }
        };
        problems.push(format!("{head} ({}):\n{}", file.display(), lines.join("\n")));
    }
    if problems.is_empty() {
        Ok(())
    } else if recordable {
        Err(format!(
            "Contracts differ from their references:\n{}\nIf the change is meant, rewrite them with \
             {UPDATE_CONTRACTS_ENV}=true and commit them.",
            problems.join("\n")
        ))
    } else {
        Err(format!("Contracts differ from their references:\n{}", problems.join("\n")))
    }
}

fn the_thirteen_contracts() -> [Contract; 13] {
    [
        contract_of::<SupervisorActor>().unwrap(),
        contract_of::<DeadLettersActor>().unwrap(),
        contract_of::<TopicActor>().unwrap(),
        contract_of::<SchedulerActor>().unwrap(),
        contract_of::<RateLimiterActor>().unwrap(),
        contract_of::<DebouncerActor>().unwrap(),
        contract_of::<BatcherActor>().unwrap(),
        contract_of::<EventActor>().unwrap(),
        contract_of::<HeartbeatWatchActor>().unwrap(),
        contract_of::<NodeDownMonitorActor>().unwrap(),
        contract_of::<PermitsActor>().unwrap(),
        contract_of::<JobGraphActor>().unwrap(),
        contract_of::<PlacementActor>().unwrap(),
    ]
}

#[test]
fn the_contracts_of_the_thirteen_types_match_their_references() {
    let contracts = the_thirteen_contracts();
    let names: Vec<&str> = contracts.iter().map(|c| c.type_name().as_str()).collect();
    assert_eq!(
        names,
        [
            "cicada.supervisor",
            "cicada.dead-letters",
            "cicada.topic",
            "cicada.scheduler",
            "cicada.rate-limiter",
            "cicada.debouncer",
            "cicada.batcher",
            "cicada.event",
            "cicada.heartbeat-watch",
            "cicada.node-down",
            "cicada.permits",
            "cicada.job-graph",
            "cicada.placement"
        ]
    );
    let update = std::env::var(UPDATE_CONTRACTS_ENV).is_ok_and(|v| v == "true");
    if let Err(e) = check_references(&contracts_dir(), &contracts, update) {
        panic!("{e}");
    }
}

/// The contract of the dead letters changed in 0.17.0 (ADR 0043): a letter holds `payload` or `payloadJson`, so its hash
/// is not the one of 0.16, and a node of 0.16 is refused against a registration of 0.17 and the other way round.
#[test]
fn the_contract_of_the_dead_letters_has_a_new_hash_since_0_17_0() {
    const HASH_OF_0_16: &str = "sha256:815160096f14f71d655450107b35a78fcc22e0f4fc774b77e5bfd7b040e2fb50";
    assert_ne!(contract_of::<DeadLettersActor>().unwrap().hash(), HASH_OF_0_16);
}

/// The event writes `FlowState::new` as raw JSON into the runs it creates, so the new defaults of the flow wire of 0.18.0
/// (ADR 0044) reach its runs, but its own contract holds no flow type: its hash is the one of 0.17.
#[test]
fn the_contract_of_the_event_is_unchanged_by_the_flow_wire_of_0_18_0() {
    const HASH_OF_0_17: &str = "sha256:5508ca9407e13322672e7e30aafe16eeb4fc04174c55c098a1a02b1d8486f48b";
    assert_eq!(contract_of::<EventActor>().unwrap().hash(), HASH_OF_0_17);
}

/// A temporary folder that holds the reference of `contract`, as the main test writes it, so that the scenarios below
/// do not depend on the files in `docs/reference/contracts`, which a first run with the update variable writes.
fn folder_with(contract: &Contract) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(format!("{}.json", contract.type_name())), reference_text(contract)).unwrap();
    dir
}

/// `contract` with `edit` applied to its JSON.
fn edited(contract: &Contract, edit: impl FnOnce(&mut Value)) -> Contract {
    let mut json = contract.to_json();
    edit(&mut json);
    Contract::from_json(&json).unwrap()
}

/// Scenario: A field of a ready-made actor changes.
#[test]
fn a_renamed_field_of_the_state_of_the_supervisor_names_the_change() {
    let supervisor = contract_of::<SupervisorActor>().unwrap();
    let renamed = edited(&supervisor, |json| {
        let properties = json["state"]["properties"].as_object_mut().unwrap();
        let children = properties.remove("children").expect("the state has children");
        properties.insert("kids".into(), children);
    });
    let dir = folder_with(&supervisor);
    let error = check_references(dir.path(), std::slice::from_ref(&renamed), false).unwrap_err();
    assert!(error.contains("cicada.supervisor") && error.contains("state schema changed"), "{error}");
    assert!(error.contains("raise VERSION to 2"), "{error}");

    let raised = renamed.versioned(2, 0);
    let error = check_references(dir.path(), std::slice::from_ref(&raised), false).unwrap_err();
    assert!(error.contains("state schema changed") && error.contains("CICADA_UPDATE_CONTRACTS=true"), "{error}");
    assert!(error.contains("- version 1 -> 2"), "{error}");
    check_references(dir.path(), std::slice::from_ref(&raised), true).unwrap();
    assert_eq!(check_references(dir.path(), &[raised], false), Ok(()));
}

/// Scenario: A ready-made reference changed at the same version.
#[test]
fn a_changed_reference_at_the_same_version_fails_with_update_and_stays() {
    let supervisor = contract_of::<SupervisorActor>().unwrap();
    let renamed = edited(&supervisor, |json| {
        let properties = json["state"]["properties"].as_object_mut().unwrap();
        let children = properties.remove("children").expect("the state has children");
        properties.insert("kids".into(), children);
    });
    let dir = folder_with(&supervisor);
    let file = dir.path().join("cicada.supervisor.json");
    let before = std::fs::read_to_string(&file).unwrap();
    let error = check_references(dir.path(), &[renamed], true).unwrap_err();
    assert!(
        error.contains(
            "cicada.supervisor: the contract changed and its version did not; raise VERSION to 2, or give the type a \
             new name"
        ),
        "{error}"
    );
    assert!(!error.contains("CICADA_UPDATE_CONTRACTS"), "{error}");
    assert!(!error.contains("snapshot"), "a reference is no snapshot: {error}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
}

/// The ready-made actors have version 1 and base version 0, but for those whose contract changed: both pools have
/// version 3, for `Withdraw` (ADR 0111) and `since`, the scheduler 2, for `clearRetry` (ADR 0119), and the dead letters
/// 2, for `DiscardAll`.
#[test]
fn the_ready_made_actors_have_the_version_of_their_last_change() {
    for contract in the_thirteen_contracts() {
        let name = contract.type_name().as_str();
        let version = match name {
            "cicada.permits" | "cicada.placement" => 3,
            "cicada.scheduler" | "cicada.dead-letters" => 2,
            _ => 1,
        };
        assert_eq!((contract.version(), contract.base_version()), (version, 0), "{name}");
    }
}

/// Scenario: Only a doc comment changes.
#[test]
fn a_reworded_doc_comment_of_the_topic_fails_and_the_update_writes_the_new_text() {
    let topic = contract_of::<TopicActor>().unwrap();
    let reworded = edited(&topic, |json| {
        json["messages"]["Publish"]["description"] = json!("Publishes a message, reworded.");
    });
    assert_eq!(reworded.hash(), topic.hash(), "a description is not in the hash");
    let dir = folder_with(&topic);
    let error = check_references(dir.path(), std::slice::from_ref(&reworded), false).unwrap_err();
    assert!(error.contains("cicada.topic") && error.contains("a description (doc comment) changed"), "{error}");
    assert!(error.contains("If the change is meant, rewrite them with CICADA_UPDATE_CONTRACTS=true"), "{error}");
    assert!(!error.contains("version raised"), "no version to raise for a description: {error}");

    check_references(dir.path(), std::slice::from_ref(&reworded), true).unwrap();
    let rewritten = std::fs::read_to_string(dir.path().join("cicada.topic.json")).unwrap();
    assert!(rewritten.contains("Publishes a message, reworded."), "{rewritten}");
    assert_eq!(check_references(dir.path(), &[reworded], false), Ok(()));
}

fn failed() -> Failed {
    Failed {
        actor: addr(&worker("a")),
        message_id: MessageId::new("m-1").unwrap(),
        message_type: "Fail".into(),
        payload: json!({}),
        correlation_id: Some("c-1".into()),
        from: None,
        error: "boom".into(),
        attempts: 1,
        cause: FailureCause::Handler,
    }
}

fn stopped() -> Stopped {
    Stopped { actor: addr(&worker("a")), cause: StopCause::Deleted, by: Some(addr(&Supervisor::named("s"))) }
}

/// The route of request `request` of the run `run`.
fn route<T>(run: &str, request: &str) -> ReplyTo<T> {
    serde_json::from_value(json!({"run": run, "request": request})).unwrap()
}

fn json_of(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).unwrap()
}

#[test]
fn the_messages_are_written_in_camel_case_and_pass_their_samples() {
    let start = StoredMessage::for_ref(&worker("a"), WorkerMsg::Begin).unwrap();
    assert_eq!(json_of(&start), json!({"type": "Begin", "payload": {}}));
    let a = addr(&worker("a"));
    let supervisor = [
        (SupervisorMsg::Start, json!({"type": "Start"})),
        (SupervisorMsg::StartChild { actor: a.clone() }, json!({"type": "StartChild", "actor": "worker/a"})),
        (SupervisorMsg::Restarted { actor: a.clone() }, json!({"type": "Restarted", "actor": "worker/a"})),
        (
            SupervisorMsg::Escalate { actor: a.clone(), error: "e".into(), restart: true },
            json!({"type": "Escalate", "actor": "worker/a", "error": "e", "restart": true}),
        ),
    ];
    for (message, written) in supervisor {
        assert_eq!(json_of(&message), written);
        assert_message_sample::<SupervisorMsg>(&written);
    }
    for message in [SupervisorMsg::Failed(failed()), SupervisorMsg::Stopped(stopped())] {
        assert_message_sample::<SupervisorMsg>(&json_of(message));
    }

    let id = MessageId::new("m-1").unwrap();
    let dead_letters = [
        (DeadLettersMsg::Redrive { message_id: id.clone() }, json!({"type": "Redrive", "messageId": "m-1"})),
        (DeadLettersMsg::Discard { message_id: id.clone() }, json!({"type": "Discard", "messageId": "m-1"})),
        (DeadLettersMsg::DiscardAll { before: None }, json!({"type": "DiscardAll"})),
        (
            DeadLettersMsg::DiscardAll { before: Some("2026-12-26T00:00:00Z".parse().unwrap()) },
            json!({"type": "DiscardAll", "before": "2026-12-26T00:00:00Z"}),
        ),
    ];
    for (message, written) in dead_letters {
        assert_eq!(json_of(&message), written);
        assert_message_sample::<DeadLettersMsg>(&written);
    }
    for message in [DeadLettersMsg::Failed(failed()), DeadLettersMsg::Stopped(stopped())] {
        assert_message_sample::<DeadLettersMsg>(&json_of(message));
    }

    let note = TopicMsg::publish(WorkerMsg::Note { text: "hi".into() }).unwrap();
    let message = json!({"type": "Note", "payload": {"text": "hi"}});
    let retried = RetryPolicy::new(3, Backoff::fixed(std::time::Duration::from_secs(5)).unwrap()).unwrap();
    let retry = json!({"maxAttempts": 3, "backoff": {"kind": "fixed", "delay": "PT5S"}});
    let topic = [
        (TopicMsg::subscribe(a.clone()), json!({"type": "Subscribe", "subscriber": "worker/a"})),
        (
            TopicMsg::subscribe_with_retry(a.clone(), retried),
            json!({"type": "Subscribe", "subscriber": "worker/a", "retry": retry}),
        ),
        (TopicMsg::Unsubscribe { subscriber: a.clone() }, json!({"type": "Unsubscribe", "subscriber": "worker/a"})),
        (note.clone(), json!({"type": "Publish", "message": message})),
    ];
    for (message, written) in topic {
        assert_eq!(json_of(&message), written);
        assert_message_sample::<TopicMsg>(&written);
    }
    let TopicMsg::Publish { message: stored } = note else { unreachable!() };
    let deliver = TopicMsg::Deliver { subscriber: a, message: stored };
    assert_eq!(json_of(&deliver), json!({"type": "Deliver", "subscriber": "worker/a", "message": message}));
    for message in [deliver, TopicMsg::Failed(failed()), TopicMsg::Stopped(stopped())] {
        assert_message_sample::<TopicMsg>(&json_of(message));
    }

    let slot: cicada::time::Timestamp = "2026-11-13T02:00:00Z".parse().unwrap();
    let every = Schedule::every(60).unwrap();
    let policy = RetryPolicy::new(3, Backoff::fixed(std::time::Duration::from_secs(300)).unwrap()).unwrap();
    let scheduler = [
        (SchedulerMsg::Start, json!({"type": "Start"})),
        (SchedulerMsg::Run { slot: None }, json!({"type": "Run", "slot": null})),
        (SchedulerMsg::Run { slot: Some(slot) }, json!({"type": "Run", "slot": "2026-11-13T02:00:00Z"})),
        (SchedulerMsg::Tick { slot }, json!({"type": "Tick", "slot": "2026-11-13T02:00:00Z"})),
        (
            SchedulerMsg::Update { schedule: None, target: None, message: None, retry: None, clear_retry: false },
            json!({"type": "Update", "schedule": null, "target": null, "message": null, "retry": null}),
        ),
        (
            SchedulerMsg::Update {
                schedule: Some(every),
                target: Some(addr(&worker("b"))),
                message: Some(StoredMessage::for_ref(&worker("b"), WorkerMsg::Note { text: "hi".into() }).unwrap()),
                retry: Some(policy),
                clear_retry: false,
            },
            json!({
                "type": "Update",
                "schedule": {"type": "every", "seconds": 60},
                "target": "worker/b",
                "message": message,
                "retry": {"maxAttempts": 3, "backoff": {"kind": "fixed", "delay": "PT5M"}}
            }),
        ),
    ];
    let clear = SchedulerMsg::Update { schedule: None, target: None, message: None, retry: None, clear_retry: true };
    let written = json!({"type": "Update", "schedule": null, "target": null, "message": null, "retry": null,
        "clearRetry": true});
    for (message, written) in scheduler.into_iter().chain([(clear, written)]) {
        assert_eq!(json_of(&message), written);
        assert_message_sample::<SchedulerMsg>(&written);
    }
    for written in [json!({"type": "Run"}), json!({"type": "Update", "message": message})] {
        assert_message_sample::<SchedulerMsg>(&written);
    }

    let fixed = json!({"maxAttempts": 2, "backoff": {"kind": "fixed", "delay": "PT10S"}});
    let two = RetryPolicy::new(2, Backoff::fixed(std::time::Duration::from_secs(10)).unwrap()).unwrap();
    let rate_limiter = [
        (
            RateLimiterMsg::submit(&worker("b"), WorkerMsg::Note { text: "hi".into() }, None).unwrap(),
            json!({"type": "Submit", "to": "worker/b", "message": message, "retry": null}),
        ),
        (
            RateLimiterMsg::submit(&worker("b"), WorkerMsg::Note { text: "hi".into() }, Some(two)).unwrap(),
            json!({"type": "Submit", "to": "worker/b", "message": message, "retry": fixed}),
        ),
    ];
    for (message, written) in rate_limiter {
        assert_eq!(json_of(&message), written);
        assert_message_sample::<RateLimiterMsg>(&written);
    }
    assert_message_sample::<RateLimiterMsg>(&json!({"type": "Submit", "to": "worker/b", "message": message}));
    for invalid in [
        json!({"message": message}),
        json!({"to": "worker/b"}),
        json!({"to": "worker/b", "message": message, "retry": {"maxAttempts": 0, "backoff": fixed["backoff"]}}),
    ] {
        assert!(cicada::message::decode::<RateLimiterMsg>("Submit", &invalid).is_err(), "{invalid}");
    }

    let two = RetryPolicy::new(2, Backoff::fixed(std::time::Duration::from_secs(10)).unwrap()).unwrap();
    let debouncer = [
        (
            DebouncerMsg::submit(&worker("b"), WorkerMsg::Note { text: "hi".into() }, None).unwrap(),
            json!({"type": "Submit", "to": "worker/b", "message": message, "retry": null}),
        ),
        (
            DebouncerMsg::submit(&worker("b"), WorkerMsg::Note { text: "hi".into() }, Some(two)).unwrap(),
            json!({"type": "Submit", "to": "worker/b", "message": message, "retry": fixed}),
        ),
        (DebouncerMsg::Flush, json!({"type": "Flush"})),
    ];
    for (message, written) in debouncer {
        assert_eq!(json_of(&message), written);
        assert_message_sample::<DebouncerMsg>(&written);
    }
    assert_message_sample::<DebouncerMsg>(&json!({"type": "Submit", "to": "worker/b", "message": message}));
    for invalid in [
        json!({"message": message}),
        json!({"to": "worker/b"}),
        json!({"to": "worker/b", "message": message, "retry": {"maxAttempts": 0, "backoff": fixed["backoff"]}}),
    ] {
        assert!(cicada::message::decode::<DebouncerMsg>("Submit", &invalid).is_err(), "{invalid}");
    }

    let batcher = [
        (BatcherMsg::add(json!({"row": 7})).unwrap(), json!({"type": "Add", "item": {"row": 7}})),
        (BatcherMsg::add(()).unwrap(), json!({"type": "Add", "item": null})),
        (BatcherMsg::add("a").unwrap(), json!({"type": "Add", "item": "a"})),
        (BatcherMsg::Flush, json!({"type": "Flush"})),
    ];
    for (message, written) in batcher {
        assert_eq!(json_of(&message), written);
        assert_message_sample::<BatcherMsg>(&written);
    }
    assert!(cicada::message::decode::<BatcherMsg>("Add", &json!({})).is_err(), "an Add needs its item");

    let event = [
        (EventMsg::Subscribe { flow: "shop.email".into() }, json!({"type": "Subscribe", "flow": "shop.email"})),
        (EventMsg::Unsubscribe { flow: "shop.email".into() }, json!({"type": "Unsubscribe", "flow": "shop.email"})),
        (EventMsg::publish(json!({"order": 7})).unwrap(), json!({"type": "Publish", "input": {"order": 7}})),
        (EventMsg::publish(()).unwrap(), json!({"type": "Publish", "input": null})),
        (EventMsg::publish([1, 2]).unwrap(), json!({"type": "Publish", "input": [1, 2]})),
        (
            EventMsg::publish_batch([json!({"row": 1}), Value::Null]).unwrap(),
            json!({"type": "PublishBatch", "items": [{"row": 1}, null]}),
        ),
        (EventMsg::publish_batch(Vec::<Value>::new()).unwrap(), json!({"type": "PublishBatch", "items": []})),
    ];
    for (message, written) in event {
        assert_eq!(json_of(&message), written);
        assert_message_sample::<EventMsg>(&written);
    }
    for (message_type, invalid) in [
        ("Publish", json!({})),
        ("PublishBatch", json!({})),
        ("PublishBatch", json!({"items": {"row": 1}})),
        ("Subscribe", json!({})),
        ("Unsubscribe", json!({"flow": 7})),
    ] {
        assert!(cicada::message::decode::<EventMsg>(message_type, &invalid).is_err(), "{message_type} {invalid}");
    }

    let heartbeat = [
        (HeartbeatWatchMsg::Beat, json!({"type": "Beat"})),
        (HeartbeatWatchMsg::Rearm, json!({"type": "Rearm"})),
        (HeartbeatWatchMsg::Expire, json!({"type": "Expire"})),
    ];
    for (message, written) in heartbeat {
        assert_eq!(json_of(&message), written);
        assert_message_sample::<HeartbeatWatchMsg>(&written);
    }
    assert!(cicada::message::decode::<HeartbeatWatchMsg>("Start", &json!({})).is_err(), "no Start message");

    for (message, written) in
        [(NodeDownMonitorMsg::Rearm, json!({"type": "Rearm"})), (NodeDownMonitorMsg::Poll, json!({"type": "Poll"}))]
    {
        assert_eq!(json_of(&message), written);
        assert_message_sample::<NodeDownMonitorMsg>(&written);
    }
    assert!(cicada::message::decode::<NodeDownMonitorMsg>("Start", &json!({})).is_err(), "no Start message");
}

/// A family of a holder of a permit: it declares `Permit` with the notice of the crate.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum BuildMsg {
    /// A notice of a permit pool.
    Permit(PermitNotice),
}

/// `build/{id}`: keeps nothing; it takes the notices of a pool.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Build {
    id: String,
}

impl ActorRef for Build {
    const TYPE: &'static str = "build";
    type Message = BuildMsg;
}

struct BuildActor;

impl Actor for BuildActor {
    type Ref = Build;
    type State = Value;

    async fn handle(&self, _turn: &mut Turn<Self>, _message: BuildMsg) -> HandlerResult {
        Ok(())
    }
}

#[test]
fn the_permit_messages_and_notices_are_written_in_camel_case_and_pass_their_samples() {
    let build = Build { id: "b1".into() };
    let permits = [
        (
            PermitsMsg::acquire("b1-1", &build, "Permit").unwrap(),
            json!({"type": "Acquire", "request": "b1-1", "to": "build/b1", "messageType": "Permit"}),
        ),
        (
            PermitsMsg::Release { request: "b1-1".into(), grant: 4 },
            json!({"type": "Release", "request": "b1-1", "grant": 4}),
        ),
        (PermitsMsg::Cancel { request: "b1-1".into() }, json!({"type": "Cancel", "request": "b1-1"})),
        (PermitsMsg::Resize { capacity: 3 }, json!({"type": "Resize", "capacity": 3})),
        (PermitsMsg::Audit, json!({"type": "Audit"})),
        (
            PermitsMsg::Notify { request: "b1-1".into(), check: true },
            json!({"type": "Notify", "request": "b1-1", "check": true}),
        ),
        (
            PermitsMsg::acquire_with("r1-1").unwrap()(route("agent/r1", "m1")),
            json!({"type": "AcquireWithReply", "request": "r1-1", "reply": {"run": "agent/r1", "request": "m1"}}),
        ),
        (
            PermitsMsg::Withdraw { request: "r1-1".into(), reply: route("agent/r1", "m1") },
            json!({"type": "Withdraw", "request": "r1-1", "reply": {"run": "agent/r1", "request": "m1"}}),
        ),
    ];
    for (message, written) in permits {
        assert_eq!(json_of(&message), written);
        assert_message_sample::<PermitsMsg>(&written);
    }
    for message in [PermitsMsg::Failed(failed()), PermitsMsg::Stopped(stopped())] {
        assert_message_sample::<PermitsMsg>(&json_of(message));
    }
    for (message_type, invalid) in [
        ("Acquire", json!({"request": "b1-1", "to": "build/b1"})),
        ("Acquire", json!({"request": "b1-1", "messageType": "Permit"})),
        ("Release", json!({"request": "b1-1"})),
        ("Release", json!({"request": "b1-1", "grant": -1})),
        ("Cancel", json!({})),
        ("Resize", json!({})),
        ("Notify", json!({"request": "b1-1"})),
        ("AcquireWithReply", json!({"request": "r1-1"})),
        ("AcquireWithReply", json!({"request": "r1-1", "reply": {"run": "agent/r1"}})),
        ("AcquireWithReply", json!({"reply": {"run": "agent/r1", "request": "m1"}})),
        ("Withdraw", json!({"request": "r1-1"})),
    ] {
        assert!(cicada::message::decode::<PermitsMsg>(message_type, &invalid).is_err(), "{message_type} {invalid}");
    }

    let kinds = [
        (PermitNoticeKind::Granted, Some(4), "granted"),
        (PermitNoticeKind::Queued, None, "queued"),
        (PermitNoticeKind::Refused, None, "refused"),
        (PermitNoticeKind::Check, Some(4), "check"),
        (PermitNoticeKind::Check, None, "check"),
        (PermitNoticeKind::Cancelled, None, "cancelled"),
    ];
    for (kind, grant, name) in kinds {
        let notice = PermitNotice { pool: "builds".into(), request: "b1-1".into(), kind, grant };
        let written = json!({"type": "Permit", "pool": "builds", "request": "b1-1", "kind": name, "grant": grant});
        assert_eq!(json_of(BuildMsg::Permit(notice.clone())), written);
        assert_message_sample::<BuildMsg>(&written);
        let BuildMsg::Permit(read) = serde_json::from_value::<BuildMsg>(written).unwrap();
        assert_eq!(read, notice);
    }
    assert_message_sample::<BuildMsg>(
        &json!({"type": "Permit", "pool": "builds", "request": "b1-1", "kind": "queued"}),
    );
    let unknown = json!({"type": "Permit", "pool": "builds", "request": "b1-1", "kind": "revoked"});
    assert!(serde_json::from_value::<BuildMsg>(unknown).is_err(), "five kinds");
}

#[test]
fn a_permits_state_is_written_in_camel_case_passes_its_samples_and_refuses_invalid_states() {
    let written = json_of(PermitsState::new(4, 100).unwrap());
    let settings = json!({"capacity": 4, "maxWaiting": 100});
    let with = |extra: Value| {
        let mut json = settings.clone();
        json.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json
    };
    assert_eq!(written, with(json!({"nextGrant": 1, "holders": [], "waiting": []})));
    assert_state_sample::<PermitsState>(&written);
    assert_state_sample::<PermitsState>(&settings);
    let holder = |request: &str, grant: u64, notified: bool| json!({"request": request, "to": "build/b1", "messageType": "Permit", "grant": grant, "notified": notified});
    let waiter = |request: &str| json!({"request": request, "to": "build/b2", "messageType": "Permit"});
    let books = with(json!({"nextGrant": 6, "holders": [holder("a", 3, true), holder("b", 5, false)],
        "waiting": [waiter("c"), waiter("d")]}));
    assert_state_sample::<PermitsState>(&books);
    assert_eq!(json_of(serde_json::from_value::<PermitsState>(books.clone()).unwrap()), books);
    let routed = with(json!({"nextGrant": 2,
        "holders": [{"request": "a", "to": "agent/r1", "replyRequest": "m1", "grant": 1, "notified": true}],
        "waiting": [{"request": "b", "to": "agent/r2", "replyRequest": "m2"}, waiter("c")]}));
    assert_state_sample::<PermitsState>(&routed);
    assert_eq!(json_of(serde_json::from_value::<PermitsState>(routed.clone()).unwrap()), routed);
    for invalid in [
        with(json!({"capacity": 1001})),
        with(json!({"capacity": -1})),
        with(json!({"maxWaiting": 1001})),
        with(json!({"nextGrant": 0})),
        with(json!({"nextGrant": 6, "holders": [holder("a", 3, true), holder("a", 5, true)]})),
        with(json!({"nextGrant": 6, "holders": [holder("a", 3, true)], "waiting": [waiter("a")]})),
        with(json!({"nextGrant": 3, "holders": [holder("a", 3, true)]})),
        with(
            json!({"nextGrant": 3, "holders": [{"request": "a", "to": "build/b1", "messageType": "Permit", "grant": 1}]}),
        ),
        with(json!({"waiting": [waiter("")]})),
        with(json!({"waiting": [waiter(&"r".repeat(201))]})),
        with(json!({"waiting": [{"request": "c", "to": "not an address", "messageType": "Permit"}]})),
        with(json!({"waiting": [{"request": "c", "to": "build/b2", "messageType": ""}]})),
        with(json!({"waiting": [{"request": "c", "to": "build/b2", "messageType": "Permit", "replyRequest": "m1"}]})),
        with(json!({"waiting": [{"request": "c", "to": "build/b2"}]})),
        with(json!({"waiting": [{"request": "c", "to": "agent/r2", "replyRequest": ""}]})),
        json!({"capacity": 1, "maxWaiting": 1, "waiting": [waiter("c"), waiter("d")]}),
        json!({"capacity": 4}),
    ] {
        assert!(serde_json::from_value::<PermitsState>(invalid.clone()).is_err(), "{invalid}");
    }
}

/// The state a pool writes with holders, one told and one not yet, and waiting requests.
#[tokio::test(start_paused = true)]
async fn the_state_a_pool_writes_passes_its_sample() {
    let test = TestActors::builder().with(|node| node.host(PermitsActor).host(BuildActor)).build().await.unwrap();
    let pool = Permits::named("builds");
    test.create(&pool, &PermitsState::new(1, 10).unwrap()).await;
    for id in ["b1", "b2", "b3", "b4"] {
        let build = Build { id: id.into() };
        test.create(&build, &json!({})).await;
        test.send(&pool, PermitsMsg::acquire(id, &build, "Permit").unwrap()).await;
    }
    test.run_until_idle().await;
    test.send(&pool, PermitsMsg::Resize { capacity: 2 }).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    let written = test.state_json(&pool).await.unwrap();
    assert_eq!(written["holders"][0]["notified"], true, "{written}");
    assert_eq!(written["holders"][1]["notified"], false, "{written}");
    assert_eq!(written["waiting"].as_array().unwrap().len(), 2, "{written}");
    assert_eq!(written["nextGrant"], 3, "{written}");
    assert_state_sample::<PermitsState>(&written);
    test.run_until_idle().await;
    let written = test.state_json(&pool).await.unwrap();
    assert_eq!(written["holders"][1]["notified"], true, "{written}");
    assert_state_sample::<PermitsState>(&written);
}

/// A family of an alert target and an asker of a placement pool: it declares `Placement` with the notice of the crate
/// and `Placed` with its answer.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum PagerMsg {
    /// A notice of a placement pool.
    Placement(PlacementNotice),
    /// An answer of a placement pool.
    Placed(PlacementAnswer),
}

/// `pager/{id}`: keeps nothing; it takes the notices of a placement pool.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Pager {
    id: String,
}

impl ActorRef for Pager {
    const TYPE: &'static str = "pager";
    type Message = PagerMsg;
}

struct PagerActor;

impl Actor for PagerActor {
    type Ref = Pager;
    type State = Value;

    async fn handle(&self, _turn: &mut Turn<Self>, _message: PagerMsg) -> HandlerResult {
        Ok(())
    }
}

#[test]
fn the_placement_messages_and_notices_are_written_in_camel_case_and_pass_their_samples() {
    let pager = Pager { id: "ops".into() };
    let placement = [
        (
            PlacementMsg::offer("mac-1", "3f9c", ["docker", "arm64"], 4).unwrap(),
            json!({"type": "Offer", "node": "mac-1", "instance": "3f9c", "labels": ["arm64", "docker"], "places": 4}),
        ),
        (
            PlacementMsg::Offer {
                node: "mac-1".into(),
                instance: "3f9c".into(),
                labels: vec!["arm64".into()],
                places: 4,
                resource: Some("4f2a:ZQ7Y".into()),
            },
            json!({"type": "Offer", "node": "mac-1", "instance": "3f9c", "labels": ["arm64"], "places": 4,
                "resource": "4f2a:ZQ7Y"}),
        ),
        (
            PlacementMsg::Duplicate { node: "mac-1".into(), host: "mac-b".into() },
            json!({"type": "Duplicate", "node": "mac-1", "host": "mac-b"}),
        ),
        (PlacementMsg::Check, json!({"type": "Check"})),
        (PlacementMsg::Rearm, json!({"type": "Rearm"})),
        (
            PlacementMsg::Alert { node: "mac-1".into(), kind: PlacementNoticeKind::Silent },
            json!({"type": "Alert", "node": "mac-1", "kind": "silent"}),
        ),
        (
            PlacementMsg::alerts(&pager, "Placement").unwrap(),
            json!({"type": "Alerts", "to": "pager/ops", "messageType": "Placement"}),
        ),
        (
            PlacementMsg::ask("run-17", ["docker", "arm64"], &pager, "Placed").unwrap(),
            json!({"type": "Ask", "holder": "run-17", "needs": ["arm64", "docker"], "to": "pager/ops",
                "messageType": "Placed"}),
        ),
        (
            PlacementMsg::Configure {
                silence: Some(std::time::Duration::from_secs(120)),
                max_nodes: None,
                max_waiting: None,
                max_holders: Some(8),
            },
            json!({"type": "Configure", "silence": "PT2M", "maxHolders": 8}),
        ),
        (
            PlacementMsg::Configure { silence: None, max_nodes: Some(5), max_waiting: Some(0), max_holders: None },
            json!({"type": "Configure", "maxNodes": 5, "maxWaiting": 0}),
        ),
        (PlacementMsg::release("run-17", 4).unwrap(), json!({"type": "Release", "holder": "run-17", "grant": 4})),
        (PlacementMsg::cancel("run-17").unwrap(), json!({"type": "Cancel", "holder": "run-17"})),
        (PlacementMsg::Notify { holder: "run-17".into() }, json!({"type": "Notify", "holder": "run-17"})),
        (PlacementMsg::drain("mac-1").unwrap(), json!({"type": "Drain", "node": "mac-1"})),
        (PlacementMsg::undrain("mac-1").unwrap(), json!({"type": "Undrain", "node": "mac-1"})),
        (PlacementMsg::gone("mac-1").unwrap(), json!({"type": "Gone", "node": "mac-1"})),
        (
            PlacementMsg::TellGone {
                holder: "run-17".into(),
                grant: 4,
                node: "mac-1".into(),
                to: pager.address().unwrap(),
                message_type: Some("Placed".into()),
                reply_request: None,
            },
            json!({"type": "TellGone", "holder": "run-17", "grant": 4, "node": "mac-1", "to": "pager/ops",
                "messageType": "Placed"}),
        ),
        (
            PlacementMsg::TellGone {
                holder: "run-17".into(),
                grant: 4,
                node: "mac-1".into(),
                to: ActorAddress::parse("seeker/r1").unwrap(),
                message_type: None,
                reply_request: Some(MessageId::new("m1").unwrap()),
            },
            json!({"type": "TellGone", "holder": "run-17", "grant": 4, "node": "mac-1", "to": "seeker/r1",
                "replyRequest": "m1"}),
        ),
        (
            PlacementMsg::ask_with("run-17", ["docker", "arm64"]).unwrap()(route("seeker/r1", "m1")),
            json!({"type": "AskWithReply", "holder": "run-17", "needs": ["arm64", "docker"],
                "reply": {"run": "seeker/r1", "request": "m1"}}),
        ),
        (
            PlacementMsg::Withdraw { holder: "run-17".into(), reply: route("seeker/r1", "m1") },
            json!({"type": "Withdraw", "holder": "run-17", "reply": {"run": "seeker/r1", "request": "m1"}}),
        ),
    ];
    for (message, written) in placement {
        assert_eq!(json_of(&message), written);
        assert_message_sample::<PlacementMsg>(&written);
    }
    for message in [PlacementMsg::Failed(failed()), PlacementMsg::Stopped(stopped())] {
        assert_message_sample::<PlacementMsg>(&json_of(message));
    }
    let empty = cicada::message::decode::<PlacementMsg>("Configure", &json!({"maxHolder": 8})).unwrap();
    let none = PlacementMsg::Configure { silence: None, max_nodes: None, max_waiting: None, max_holders: None };
    assert_eq!(empty, none, "an unknown field reads as absent; the pool refuses a Configure without a setting");
    assert_message_sample::<PlacementMsg>(&json!({"type": "Configure", "silence": null, "maxHolders": null}));
    for (message_type, invalid) in [
        ("Offer", json!({"node": "mac-1", "instance": "3f9c", "labels": []})),
        ("Offer", json!({"node": "mac-1", "instance": "3f9c", "places": 1})),
        ("Offer", json!({"node": "mac-1", "labels": [], "places": 1})),
        ("Offer", json!({"node": "mac-1", "instance": "3f9c", "labels": [], "places": -1})),
        ("Offer", json!({"node": "mac-1", "instance": "3f9c", "labels": [], "places": 1, "resource": 7})),
        ("Duplicate", json!({"node": "mac-1"})),
        ("Duplicate", json!({"host": "mac-b"})),
        ("Alert", json!({"node": "mac-1", "kind": "gone"})),
        ("Alert", json!({"node": "mac-1"})),
        ("Alerts", json!({"to": "pager/ops"})),
        ("Alerts", json!({"to": "not an address", "messageType": "Placement"})),
        ("Ask", json!({"holder": "run-17", "needs": [], "to": "pager/ops"})),
        ("Ask", json!({"holder": "run-17", "to": "pager/ops", "messageType": "Placed"})),
        ("Ask", json!({"needs": [], "to": "pager/ops", "messageType": "Placed"})),
        ("Configure", json!({"silence": 60.5})),
        ("Configure", json!({"silence": "a minute"})),
        ("Configure", json!({"maxHolders": -1})),
        ("Configure", json!({"maxNodes": "5"})),
        ("Release", json!({"holder": "run-17"})),
        ("Release", json!({"holder": "run-17", "grant": -1})),
        ("Cancel", json!({})),
        ("Notify", json!({})),
        ("Drain", json!({})),
        ("Undrain", json!({})),
        ("Gone", json!({})),
        ("TellGone", json!({"holder": "run-17", "node": "mac-1", "to": "pager/ops", "messageType": "Placed"})),
        ("TellGone", json!({"holder": "run-17", "grant": 4, "to": "pager/ops", "messageType": "Placed"})),
        ("AskWithReply", json!({"holder": "run-17", "needs": []})),
        ("AskWithReply", json!({"holder": "run-17", "needs": [], "reply": {"request": "m1"}})),
        ("AskWithReply", json!({"needs": [], "reply": {"run": "seeker/r1", "request": "m1"}})),
        ("Withdraw", json!({"holder": "run-17"})),
    ] {
        assert!(cicada::message::decode::<PlacementMsg>(message_type, &invalid).is_err(), "{message_type} {invalid}");
    }

    for (kind, name) in [
        (PlacementNoticeKind::Silent, "silent"),
        (PlacementNoticeKind::Back, "back"),
        (PlacementNoticeKind::Conflict, "conflict"),
        (PlacementNoticeKind::Full, "full"),
    ] {
        let notice = PlacementNotice { pool: "runners".into(), node: "mac-1".into(), kind };
        let written = json!({"type": "Placement", "pool": "runners", "node": "mac-1", "kind": name});
        assert_eq!(json_of(PagerMsg::Placement(notice.clone())), written);
        assert_message_sample::<PagerMsg>(&written);
        let PagerMsg::Placement(read) = serde_json::from_value::<PagerMsg>(written).unwrap() else { panic!() };
        assert_eq!(read, notice);
    }
    let unknown = json!({"type": "Placement", "pool": "runners", "node": "mac-1", "kind": "live"});
    assert!(serde_json::from_value::<PagerMsg>(unknown).is_err(), "four kinds");

    let answer = |kind, grant: Option<u64>, node: Option<&str>, reason| PlacementAnswer {
        pool: "runners".into(),
        holder: "run-17".into(),
        kind,
        grant,
        node: node.map(Into::into),
        reason,
    };
    let base = json!({"type": "Placed", "pool": "runners", "holder": "run-17"});
    let with = |extra: Value| {
        let mut json = base.clone();
        json.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json
    };
    for (answer, written) in [
        (
            answer(PlacementAnswerKind::Granted, Some(4), Some("mac-1"), None),
            with(json!({"kind": "granted", "grant": 4, "node": "mac-1"})),
        ),
        (answer(PlacementAnswerKind::Queued, None, None, None), with(json!({"kind": "queued"}))),
        (answer(PlacementAnswerKind::Cancelled, None, None, None), with(json!({"kind": "cancelled"}))),
        (
            answer(PlacementAnswerKind::Gone, Some(4), Some("mac-1"), None),
            with(json!({"kind": "gone", "grant": 4, "node": "mac-1"})),
        ),
        (
            answer(PlacementAnswerKind::Refused, None, None, Some(PlacementRefusal::NoNode)),
            with(json!({"kind": "refused", "reason": "noNode"})),
        ),
        (
            answer(PlacementAnswerKind::Refused, None, None, Some(PlacementRefusal::LineFull)),
            with(json!({"kind": "refused", "reason": "lineFull"})),
        ),
        (
            answer(PlacementAnswerKind::Refused, None, None, Some(PlacementRefusal::PoolFull)),
            with(json!({"kind": "refused", "reason": "poolFull"})),
        ),
    ] {
        assert_eq!(json_of(PagerMsg::Placed(answer.clone())), written);
        assert_message_sample::<PagerMsg>(&written);
        let PagerMsg::Placed(read) = serde_json::from_value::<PagerMsg>(written).unwrap() else { panic!() };
        assert_eq!(read, answer);
    }
    assert_message_sample::<PagerMsg>(&with(json!({"kind": "granted", "grant": null, "node": null, "reason": null})));
    for invalid in [with(json!({"kind": "revoked"})), with(json!({"kind": "refused", "reason": "tired"}))] {
        assert!(serde_json::from_value::<PagerMsg>(invalid.clone()).is_err(), "{invalid}");
    }
}

#[test]
fn a_placement_state_is_written_in_camel_case_passes_its_samples_and_refuses_invalid_states() {
    let written = json_of(PlacementState::new(std::time::Duration::from_secs(60), 1000, 100, 1000).unwrap());
    let settings = json!({"silence": "PT1M", "maxNodes": 1000, "maxWaiting": 100, "maxHolders": 1000});
    let with = |extra: Value| {
        let mut json = settings.clone();
        json.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json
    };
    assert_eq!(
        written,
        with(json!({"alerts": null, "nodes": {}, "nextGrant": 1, "holders": [], "waiting": [], "contested": [],
            "armed": null, "armedId": null}))
    );
    assert_state_sample::<PlacementState>(&written);
    assert_state_sample::<PlacementState>(&settings);
    let node = |status: &str| {
        json!({"instance": "3f9c", "labels": ["arm64", "docker"], "places": 4,
        "heardAt": "2026-01-01T00:00:00Z", "status": status, "draining": status == "silent"})
    };
    let holder = |holder: &str, grant: u64, notified: bool| {
        json!({"holder": holder, "needs": ["arm64"], "to": "pager/ops", "messageType": "Placed", "grant": grant,
            "node": "mac-1", "notified": notified})
    };
    let waiter = |holder: &str| json!({"holder": holder, "needs": ["gpu"], "to": "pager/ops", "messageType": "Placed"});
    let mut marked = node("live");
    marked["conflict"] = json!({"instance": "b2c4", "at": "2026-01-01T00:00:10Z"});
    marked["resource"] = json!("4f2a:ZQ7Y");
    let books = with(json!({"alerts": {"to": "pager/ops", "messageType": "Placement"},
        "nodes": {"mac-1": marked, "mac-2": node("silent")}, "nextGrant": 6,
        "holders": [holder("r1", 3, true), holder("r2", 5, false)], "waiting": [waiter("r3")],
        "contested": [{"resource": "4f2a:ZQ7Y", "node": "mac-3", "at": "2026-01-01T00:00:20Z"}],
        "full": {"node": "mac-5", "at": "2026-01-01T00:00:30Z"},
        "armed": "2026-01-01T00:01:00Z", "armedId": "c1"}));
    assert_state_sample::<PlacementState>(&books);
    assert_eq!(json_of(serde_json::from_value::<PlacementState>(books.clone()).unwrap()), books);
    let routed = with(json!({"nodes": {"mac-1": node("silent")}, "nextGrant": 2,
        "holders": [{"holder": "r1", "needs": ["arm64"], "to": "seeker/r1", "replyRequest": "m1", "grant": 1,
            "node": "mac-1", "notified": false}],
        "waiting": [{"holder": "r2", "needs": [], "to": "seeker/r2", "replyRequest": "m2"}, waiter("r3")]}));
    assert_state_sample::<PlacementState>(&routed);
    let read = json_of(serde_json::from_value::<PlacementState>(routed.clone()).unwrap());
    assert_eq!((&read["holders"], &read["waiting"]), (&routed["holders"], &routed["waiting"]));
    let mut reported = node("live");
    reported["conflict"] = json!({"instance": "3f9c", "at": "2026-01-01T00:00:10Z", "host": "mac-b"});
    let reported = with(json!({"nodes": {"mac-1": reported}, "armed": "2026-01-01T00:01:00Z", "armedId": "c1"}));
    assert_state_sample::<PlacementState>(&reported);
    let lowered = json!({"silence": "PT1M", "maxNodes": 1, "maxWaiting": 0, "maxHolders": 1,
        "nodes": {"mac-1": node("silent"), "mac-2": node("silent")}, "nextGrant": 6,
        "holders": [holder("r1", 3, true), holder("r2", 5, true)], "waiting": [waiter("r3")]});
    assert_state_sample::<PlacementState>(&lowered);
    assert_eq!(
        json_of(serde_json::from_value::<PlacementState>(lowered.clone()).unwrap())["holders"],
        lowered["holders"]
    );
    let read = json_of(serde_json::from_value::<PlacementState>(reported.clone()).unwrap());
    assert_eq!(read["nodes"], reported["nodes"]);
    let mut silent_marked = node("silent");
    silent_marked["conflict"] = json!({"instance": "b2c4", "at": "2026-01-01T00:00:10Z"});
    let mut self_marked = node("live");
    self_marked["conflict"] = json!({"instance": "3f9c", "at": "2026-01-01T00:00:10Z"});
    let mut no_time = node("live");
    no_time["conflict"] = json!({"instance": "b2c4"});
    let live =
        |entry: Value| with(json!({"nodes": {"mac-1": entry}, "armed": "2026-01-01T00:01:00Z", "armedId": "c1"}));
    let mut holds = node("live");
    holds["resource"] = json!("4f2a:ZQ7Y");
    let full = with(json!({"full": {"node": "mac-5", "at": "2026-01-01T00:00:30Z"}, "armed": "2026-01-01T00:01:00Z",
        "armedId": "c1"}));
    assert_state_sample::<PlacementState>(&full);
    for invalid in [
        with(json!({"full": {"node": "mac-5", "at": "2026-01-01T00:00:30Z"}})),
        with(json!({"full": {"node": "mac-5"}, "armed": "2026-01-01T00:01:00Z", "armedId": "c1"})),
        with(json!({"nodes": {"mac-1": holds.clone(), "mac-2": holds}, "armed": "2026-01-01T00:01:00Z",
            "armedId": "c1"})),
        with(json!({"contested": [{"resource": "4f2a:ZQ7Y", "node": "mac-3"}], "armed": "2026-01-01T00:01:00Z",
            "armedId": "c1"})),
        with(json!({"nodes": {"mac-1": silent_marked}})),
        live(self_marked),
        live(no_time),
        with(json!({"silence": "PT0S"})),
        with(json!({"silence": "P2D"})),
        with(json!({"silence": 60})),
        with(json!({"maxNodes": 0})),
        with(json!({"maxNodes": 1001})),
        with(json!({"nodes": {"mac-1": node("live")}})),
        with(json!({"nodes": {"mac-1": node("asleep")}})),
        with(json!({"nodes": {"mac-1": node("silent")}, "armed": "2026-01-01T00:01:00Z", "armedId": "c1"})),
        with(json!({"nodes": {"mac-1": node("live")}, "armed": "2026-01-01T00:01:00Z"})),
        with(json!({"nodes": {"mac-1": node("live")}, "armedId": "c1"})),
        with(json!({"alerts": {"to": "pager/ops", "messageType": ""}})),
        with(json!({"waiting": [{"holder": "r2", "needs": [], "to": "seeker/r2"}]})),
        with(json!({"waiting": [{"holder": "r2", "needs": [], "to": "seeker/r2", "messageType": "Placed",
            "replyRequest": "m2"}]})),
        with(json!({"maxWaiting": 1001})),
        with(json!({"maxHolders": 0})),
        with(json!({"nextGrant": 0})),
        with(json!({"nodes": {"mac-2": node("silent")}, "nextGrant": 6, "holders": [holder("r1", 3, true)]})),
        with(json!({"nodes": {"mac-1": node("silent")}, "nextGrant": 3, "holders": [holder("r1", 3, true)]})),
        with(json!({"nodes": {"mac-1": node("silent")}, "nextGrant": 6, "holders": [holder("r1", 3, true)],
            "waiting": [waiter("r1")]})),
        with(json!({"waiting": [{"holder": "r3", "needs": ["gpu"], "to": "pager/ops"}]})),
        json!({"silence": "PT1M", "maxNodes": 1, "maxHolders": 1}),
        json!({"silence": "PT1M", "maxNodes": 1, "maxWaiting": 1}),
        json!({"silence": "PT1M"}),
    ] {
        assert!(serde_json::from_value::<PlacementState>(invalid.clone()).is_err(), "{invalid}");
    }
}

/// The state a pool writes with a live node, a silent one, an alert target, holders, one told and one not yet, and a
/// waiting ask; then a draining node, a node in conflict, that node reported duplicate, a node holding a resource key
/// and another contesting it; and the pool full.
#[tokio::test(start_paused = true)]
async fn the_state_a_placement_pool_writes_passes_its_sample() {
    let test = TestActors::builder().with(|node| node.host(PlacementActor).host(PagerActor)).build().await.unwrap();
    let (pool, pager) = (Placement::named("runners"), Pager { id: "ops".into() });
    test.create(&pager, &json!({})).await;
    test.create(&pool, &PlacementState::new(std::time::Duration::from_secs(60), 10, 10, 10).unwrap()).await;
    test.send(&pool, PlacementMsg::alerts(&pager, "Placement").unwrap()).await;
    test.send(&pool, PlacementMsg::offer("mac-1", "3f9c", ["arm64"], 4).unwrap()).await;
    test.run_until_idle().await;
    test.advance_time_by(std::time::Duration::from_secs(30)).await;
    test.send(&pool, PlacementMsg::offer("mac-2", "7a1e", ["x86_64", "docker"], 0).unwrap()).await;
    test.run_until_idle().await;
    test.advance_time_by(std::time::Duration::from_secs(30)).await;
    let written = test.state_json(&pool).await.unwrap();
    assert_eq!(written["nodes"]["mac-1"]["status"], "silent", "{written}");
    assert_eq!(written["nodes"]["mac-2"]["status"], "live", "{written}");
    assert_eq!(written["nodes"]["mac-2"]["labels"], json!(["docker", "x86_64"]), "{written}");
    assert_state_sample::<PlacementState>(&written);
    assert!(test.failures().await.is_empty(), "the silent notice went to the pager");

    test.send(&pool, PlacementMsg::offer("mac-2", "7a1e", ["x86_64", "docker"], 1).unwrap()).await;
    for holder in ["r1", "r2", "r3"] {
        test.send(&pool, PlacementMsg::ask(holder, ["docker"], &pager, "Placed").unwrap()).await;
    }
    test.run_until_idle().await;
    test.send(&pool, PlacementMsg::release("r1", 1).unwrap()).await;
    assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1);
    let written = test.state_json(&pool).await.unwrap();
    assert_eq!(written["holders"][0]["holder"], "r2", "{written}");
    assert_eq!(written["holders"][0]["notified"], false, "{written}");
    assert_eq!(written["waiting"][0]["holder"], "r3", "{written}");
    assert_eq!(written["nextGrant"], 3, "{written}");
    assert_state_sample::<PlacementState>(&written);
    test.run_until_idle().await;
    let written = test.state_json(&pool).await.unwrap();
    assert_eq!(written["holders"][0]["notified"], true, "{written}");
    assert_state_sample::<PlacementState>(&written);
    test.send(&pool, PlacementMsg::drain("mac-2").unwrap()).await;
    test.run_until_idle().await;
    let written = test.state_json(&pool).await.unwrap();
    assert_eq!(
        (&written["nodes"]["mac-2"]["draining"], &written["nodes"]["mac-1"]["draining"]),
        (&json!(true), &json!(false))
    );
    assert_state_sample::<PlacementState>(&written);
    test.send(&pool, PlacementMsg::offer("mac-2", "b2c4", ["x86_64"], 3).unwrap()).await;
    test.run_until_idle().await;
    let written = test.state_json(&pool).await.unwrap();
    assert_eq!(written["nodes"]["mac-2"]["conflict"]["instance"], "b2c4", "{written}");
    assert_eq!(written["nodes"]["mac-2"]["instance"], "7a1e", "{written}");
    assert_state_sample::<PlacementState>(&written);
    test.send(&pool, PlacementMsg::Duplicate { node: "mac-2".into(), host: "mac-b".into() }).await;
    test.run_until_idle().await;
    let written = test.state_json(&pool).await.unwrap();
    assert_eq!(written["nodes"]["mac-2"]["conflict"]["host"], "mac-b", "{written}");
    assert_state_sample::<PlacementState>(&written);
    for node in ["mac-3", "mac-4"] {
        let offer = PlacementMsg::Offer {
            node: node.into(),
            instance: "c5d6".into(),
            labels: vec!["arm64".into()],
            places: 2,
            resource: Some("4f2a:ZQ7Y".into()),
        };
        test.send(&pool, offer).await;
        test.run_until_idle().await;
    }
    let written = test.state_json(&pool).await.unwrap();
    assert_eq!(written["nodes"]["mac-3"]["resource"], "4f2a:ZQ7Y", "{written}");
    assert_eq!(written["contested"][0]["node"], "mac-4", "{written}");
    assert_state_sample::<PlacementState>(&written);
    let configure = PlacementMsg::Configure { silence: None, max_nodes: Some(3), max_waiting: None, max_holders: None };
    test.send(&pool, configure).await;
    test.send(&pool, PlacementMsg::offer("mac-5", "e7f8", ["arm64"], 1).unwrap()).await;
    test.run_until_idle().await;
    let written = test.state_json(&pool).await.unwrap();
    assert_eq!(written["full"]["node"], "mac-5", "{written}");
    assert_state_sample::<PlacementState>(&written);
}

/// A family of a worker and report target of a job graph: it declares `Build` with the job message of the crate,
/// `CancelBuild` with its cancel message and `GraphEnded` with its end report.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum CiMsg {
    /// A job message.
    Build(JobStart),
    /// A cancel message.
    CancelBuild(JobCancel),
    /// The end report of a run.
    GraphEnded(JobGraphEnd),
}

/// `ci/{id}`: keeps nothing; it takes the job messages and the end report of a run.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Ci {
    id: String,
}

impl ActorRef for Ci {
    const TYPE: &'static str = "ci";
    type Message = CiMsg;
}

struct CiActor;

impl Actor for CiActor {
    type Ref = Ci;
    type State = Value;

    async fn handle(&self, _turn: &mut Turn<Self>, _message: CiMsg) -> HandlerResult {
        Ok(())
    }
}

#[test]
fn the_job_graph_messages_job_message_and_end_report_are_written_in_camel_case_and_pass_their_samples() {
    let start = JobStart { run: "run-7".into(), job: "build".into(), attempt: 2, input: json!({"ref": "main"}) };
    let messages = [
        (JobGraphMsg::Start, json!({"type": "Start"})),
        (JobGraphMsg::Report, json!({"type": "Report"})),
        (
            JobGraphMsg::succeeded(&start, json!({"artifact": "app.tar"})).unwrap(),
            json!({"type": "Result", "job": "build", "attempt": 2, "outcome": "succeeded",
                "output": {"artifact": "app.tar"}, "reason": null}),
        ),
        (
            JobGraphMsg::failed(&start, "it broke"),
            json!({"type": "Result", "job": "build", "attempt": 2, "outcome": "failed", "output": null,
                "reason": "it broke"}),
        ),
        (
            JobGraphMsg::Dispatch { job: "build".into(), attempt: 2 },
            json!({"type": "Dispatch", "job": "build", "attempt": 2}),
        ),
        (JobGraphMsg::Cancel { job: Some("build".into()) }, json!({"type": "Cancel", "job": "build"})),
        (JobGraphMsg::Cancel { job: None }, json!({"type": "Cancel", "job": null})),
        (
            JobGraphMsg::SendCancel { job: "build".into(), attempt: 2 },
            json!({"type": "SendCancel", "job": "build", "attempt": 2}),
        ),
        (JobGraphMsg::Retry { job: "build".into() }, json!({"type": "Retry", "job": "build"})),
    ];
    for (message, written) in messages {
        assert_eq!(json_of(&message), written);
        assert_message_sample::<JobGraphMsg>(&written);
    }
    assert_message_sample::<JobGraphMsg>(&json!({"type": "Result", "job": "build", "attempt": 2,
        "outcome": "succeeded"}));
    assert_message_sample::<JobGraphMsg>(&json!({"type": "Cancel"}));
    let all = cicada::message::decode::<JobGraphMsg>("Cancel", &json!({})).unwrap();
    assert_eq!(all, JobGraphMsg::Cancel { job: None }, "an absent job: every job");
    for message in [JobGraphMsg::Failed(failed()), JobGraphMsg::Stopped(stopped())] {
        assert_message_sample::<JobGraphMsg>(&json_of(message));
    }
    for (message_type, invalid) in [
        ("Result", json!({"job": "build", "attempt": 2})),
        ("Result", json!({"job": "build", "attempt": 2, "outcome": "cancelled"})),
        ("Result", json!({"job": "build", "attempt": -1, "outcome": "failed"})),
        ("Result", json!({"attempt": 2, "outcome": "failed"})),
        ("Dispatch", json!({"job": "build"})),
        ("Cancel", json!({"job": 7})),
        ("SendCancel", json!({"job": "build"})),
        ("SendCancel", json!({"attempt": 2})),
        ("Retry", json!({})),
        ("Retry", json!({"job": null})),
    ] {
        assert!(cicada::message::decode::<JobGraphMsg>(message_type, &invalid).is_err(), "{message_type} {invalid}");
    }

    let written = json!({"type": "Build", "run": "run-7", "job": "build", "attempt": 2, "input": {"ref": "main"}});
    assert_eq!(json_of(CiMsg::Build(start.clone())), written);
    assert_message_sample::<CiMsg>(&written);
    let CiMsg::Build(read) = serde_json::from_value::<CiMsg>(written).unwrap() else { panic!("a job message") };
    assert_eq!(read, start);

    let cancel = JobCancel { run: "run-7".into(), job: "build".into(), attempt: 2 };
    let written = json!({"type": "CancelBuild", "run": "run-7", "job": "build", "attempt": 2});
    assert_eq!(json_of(CiMsg::CancelBuild(cancel.clone())), written);
    assert_message_sample::<CiMsg>(&written);
    let CiMsg::CancelBuild(read) = serde_json::from_value::<CiMsg>(written).unwrap() else { panic!("a cancel") };
    assert_eq!(read, cancel);

    let end = json!({"type": "GraphEnded", "run": "run-7", "end": 2, "status": "failed", "jobs": [
        {"name": "build", "status": "succeeded", "attempt": 1, "output": {"artifact": "app.tar"}, "reason": null},
        {"name": "test", "status": "failed", "attempt": 1, "output": null, "reason": "3 tests failed"},
        {"name": "deploy", "status": "waiting", "attempt": null, "output": null, "reason": null}]});
    assert_message_sample::<CiMsg>(&end);
    let CiMsg::GraphEnded(read) = serde_json::from_value::<CiMsg>(end.clone()).unwrap() else { panic!("a report") };
    assert_eq!(json_of(CiMsg::GraphEnded(read)), end);
    for status in ["running", "succeeded", "failed", "cancelled"] {
        let end = json!({"type": "GraphEnded", "run": "r", "end": 1, "status": status, "jobs": []});
        assert_message_sample::<CiMsg>(&end);
    }
    for status in ["waiting", "running", "succeeded", "failed", "skipped", "cancelled"] {
        let job = json!({"name": "a", "status": status, "attempt": null, "output": null, "reason": null});
        let end = json!({"type": "GraphEnded", "run": "r", "end": 1, "status": "failed", "jobs": [job]});
        assert_message_sample::<CiMsg>(&end);
    }
    let unnumbered = json!({"type": "GraphEnded", "run": "r", "status": "failed", "jobs": []});
    assert!(serde_json::from_value::<CiMsg>(unnumbered).is_err(), "an end report names its end");
}

#[test]
fn a_job_graph_state_is_written_in_camel_case_passes_its_samples_and_refuses_invalid_states() {
    let ci = Ci { id: "run-7".into() };
    let jobs = vec![
        GraphJob::new("build", &ci, "Build", json!({})).unwrap(),
        GraphJob::new("test", &ci, "Build", json!({"suite": "all"})).unwrap().with_needs(["build"]),
    ];
    let written = json_of(JobGraphState::new(jobs, 2, &ci, "GraphEnded").unwrap());
    let job = |name: &str, needs: Value, input: Value| json!({"name": name, "needs": needs, "to": "ci/run-7", "messageType": "Build", "input": input});
    let created = json!({"maxInFlight": 2, "reportTo": "ci/run-7", "reportType": "GraphEnded",
        "jobs": [job("build", json!([]), json!({})), job("test", json!(["build"]), json!({"suite": "all"}))]});
    let mut full = created.clone();
    full["status"] = json!("running");
    full["endedAt"] = Value::Null;
    full["ends"] = json!(0);
    for entry in full["jobs"].as_array_mut().unwrap() {
        entry["cancelType"] = Value::Null;
        entry["status"] = json!("waiting");
        entry["output"] = Value::Null;
        entry["attempts"] = json!([]);
    }
    assert_eq!(written, full);
    assert_state_sample::<JobGraphState>(&written);
    assert_state_sample::<JobGraphState>(&created);
    let mid_run = json!({"maxInFlight": 2, "reportTo": "ci/run-7", "reportType": "GraphEnded", "status": "running",
        "endedAt": null, "ends": 0, "jobs": [
            {"name": "build", "needs": [], "to": "ci/run-7", "messageType": "Build", "cancelType": null,
             "input": {}, "status": "succeeded", "output": {"artifact": "app.tar"}, "attempts": [{"attempt": 1,
             "dispatchedAt": "2026-01-01T00:00:00Z", "endedAt": "2026-01-01T00:00:05Z", "outcome": "succeeded",
             "reason": null}]},
            {"name": "test", "needs": ["build"], "to": "ci/run-7", "messageType": "Build", "cancelType": null,
             "input": {}, "status": "running", "output": null, "attempts": [{"attempt": 1, "dispatchedAt": null,
             "endedAt": null, "outcome": null, "reason": null}]}]});
    assert_state_sample::<JobGraphState>(&mid_run);
    assert_eq!(json_of(serde_json::from_value::<JobGraphState>(mid_run.clone()).unwrap()), mid_run);
    let with = |edit: &dyn Fn(&mut Value)| {
        let mut json = mid_run.clone();
        edit(&mut json);
        json
    };
    for invalid in [
        with(&|j| j["maxInFlight"] = json!(0)),
        with(&|j| j["maxInFlight"] = json!(101)),
        with(&|j| j["reportType"] = json!("")),
        with(&|j| j["reportTo"] = json!("not an address")),
        with(&|j| j["status"] = json!("done")),
        with(&|j| j["jobs"] = json!([])),
        with(&|j| j["jobs"][1]["needs"] = json!(["test"])),
        with(&|j| j["jobs"][1]["needs"] = json!(["deploy"])),
        with(&|j| j["jobs"][0]["needs"] = json!(["test"])),
        with(&|j| j["jobs"][1]["name"] = json!("build")),
        with(&|j| j["jobs"][1]["status"] = json!("waiting")),
        with(&|j| j["jobs"][0]["attempts"][0]["outcome"] = json!("cancelled")),
        with(&|j| j["jobs"][1]["attempts"][0]["attempt"] = json!(0)),
        with(&|j| j.as_object_mut().unwrap().remove("jobs").map(drop).unwrap()),
    ] {
        assert!(serde_json::from_value::<JobGraphState>(invalid.clone()).is_err(), "{invalid}");
    }
    let ended = json!({"maxInFlight": 2, "reportTo": "ci/run-7", "reportType": "GraphEnded", "status": "failed",
        "endedAt": "2026-01-01T00:00:09Z", "ends": 1, "jobs": [
            {"name": "build", "needs": [], "to": "ci/run-7", "messageType": "Build", "cancelType": null,
             "input": {}, "status": "failed", "output": null, "attempts": [{"attempt": 1,
             "dispatchedAt": "2026-01-01T00:00:00Z", "endedAt": "2026-01-01T00:00:05Z", "outcome": "failed",
             "reason": "the worker went away (deleted)"}]},
            {"name": "test", "needs": ["build"], "to": "ci/run-7", "messageType": "Build", "cancelType": null,
             "input": {}, "status": "skipped", "output": null, "attempts": []},
            {"name": "deploy", "needs": ["test"], "to": "ci/run-7", "messageType": "Build", "cancelType": null,
             "input": {}, "status": "skipped", "output": null, "attempts": []},
            {"name": "lint", "needs": [], "to": "ci/run-7", "messageType": "Build", "cancelType": null,
             "input": {}, "status": "succeeded", "output": null, "attempts": [{"attempt": 1,
             "dispatchedAt": "2026-01-01T00:00:00Z", "endedAt": "2026-01-01T00:00:09Z", "outcome": "succeeded",
             "reason": null}]}]});
    assert_state_sample::<JobGraphState>(&ended);
    assert_eq!(json_of(serde_json::from_value::<JobGraphState>(ended.clone()).unwrap()), ended);
    let with = |edit: &dyn Fn(&mut Value)| {
        let mut json = ended.clone();
        edit(&mut json);
        json
    };
    for invalid in [
        with(&|j| j["status"] = json!("succeeded")),
        with(&|j| j["status"] = json!("cancelled")),
        with(&|j| j["jobs"][2]["status"] = json!("waiting")),
        with(&|j| j["jobs"][1]["attempts"] = j["jobs"][0]["attempts"].clone()),
        with(&|j| j["jobs"][3]["status"] = json!("skipped")),
        with(&|j| j["ends"] = json!(0)),
        with(&|j| j.as_object_mut().unwrap().remove("ends").map(drop).unwrap()),
        with(&|j| j["ends"] = json!(-1)),
    ] {
        assert!(serde_json::from_value::<JobGraphState>(invalid.clone()).is_err(), "{invalid}");
    }
    let cancelled = json!({"maxInFlight": 2, "reportTo": "ci/run-7", "reportType": "GraphEnded", "status": "cancelled",
        "endedAt": "2026-01-01T00:00:09Z", "ends": 1, "jobs": [
            {"name": "build", "needs": [], "to": "ci/run-7", "messageType": "Build", "cancelType": "CancelBuild",
             "input": {}, "status": "cancelled", "output": null, "attempts": [{"attempt": 1,
             "dispatchedAt": "2026-01-01T00:00:00Z", "endedAt": "2026-01-01T00:00:09Z", "outcome": "cancelled",
             "reason": "cancelled"}]},
            {"name": "test", "needs": ["build"], "to": "ci/run-7", "messageType": "Build", "cancelType": null,
             "input": {}, "status": "skipped", "output": null, "attempts": []},
            {"name": "lint", "needs": [], "to": "ci/run-7", "messageType": "Build", "cancelType": "CancelBuild",
             "input": {}, "status": "cancelled", "output": null, "attempts": []}]});
    assert_state_sample::<JobGraphState>(&cancelled);
    assert_eq!(json_of(serde_json::from_value::<JobGraphState>(cancelled.clone()).unwrap()), cancelled);
    let with = |edit: &dyn Fn(&mut Value)| {
        let mut json = cancelled.clone();
        edit(&mut json);
        json
    };
    for invalid in [
        with(&|j| j["jobs"][0]["attempts"][0]["outcome"] = json!("succeeded")),
        with(&|j| j["jobs"][0]["cancelType"] = json!("")),
        with(&|j| j["jobs"][0]["cancelType"] = json!(7)),
        with(&|j| j["status"] = json!("failed")),
    ] {
        assert!(serde_json::from_value::<JobGraphState>(invalid.clone()).is_err(), "{invalid}");
    }
    // Reopened by a `Retry` after its first end: `build` waits with its failed attempt, and was cancelled once before.
    let reopened = json!({"maxInFlight": 1, "reportTo": "ci/run-7", "reportType": "GraphEnded", "status": "running",
        "endedAt": null, "ends": 1, "jobs": [
            {"name": "build", "needs": [], "to": "ci/run-7", "messageType": "Build", "cancelType": "CancelBuild",
             "input": {}, "status": "waiting", "output": null, "attempts": [{"attempt": 1,
             "dispatchedAt": "2026-01-01T00:00:00Z", "endedAt": "2026-01-01T00:00:05Z", "outcome": "cancelled",
             "reason": "cancelled"}, {"attempt": 2, "dispatchedAt": "2026-01-01T00:00:06Z",
             "endedAt": "2026-01-01T00:00:09Z", "outcome": "failed", "reason": "exit 1"}]},
            {"name": "test", "needs": ["build"], "to": "ci/run-7", "messageType": "Build", "cancelType": null,
             "input": {}, "status": "waiting", "output": null, "attempts": []},
            {"name": "lint", "needs": [], "to": "ci/run-7", "messageType": "Build", "cancelType": null,
             "input": {}, "status": "running", "output": null, "attempts": [{"attempt": 1, "dispatchedAt": null,
             "endedAt": null, "outcome": null, "reason": null}]}]});
    assert_state_sample::<JobGraphState>(&reopened);
    assert_eq!(json_of(serde_json::from_value::<JobGraphState>(reopened.clone()).unwrap()), reopened);
    let with = |edit: &dyn Fn(&mut Value)| {
        let mut json = reopened.clone();
        edit(&mut json);
        json
    };
    for invalid in [
        with(&|j| j["jobs"][0]["attempts"][1]["outcome"] = json!("succeeded")),
        with(&|j| j["jobs"][0]["status"] = json!("skipped")),
        with(&|j| j["jobs"][1]["status"] = json!("skipped")),
    ] {
        assert!(serde_json::from_value::<JobGraphState>(invalid.clone()).is_err(), "{invalid}");
    }
}

/// The states a run writes: mid-run with a job dispatched and one not yet, ended, ended with a skipped job, cancelled,
/// reopened by a `Retry`, and ended again.
#[tokio::test(start_paused = true)]
async fn the_states_a_run_writes_pass_their_sample() {
    let test = TestActors::builder().with(|node| node.host(JobGraphActor).host(CiActor)).build().await.unwrap();
    let ci = Ci { id: "run-7".into() };
    test.create(&ci, &json!({})).await;
    let jobs = vec![
        GraphJob::new("build", &ci, "Build", json!({})).unwrap(),
        GraphJob::new("lint", &ci, "Build", json!({})).unwrap(),
        GraphJob::new("test", &ci, "Build", json!({})).unwrap().with_needs(["build"]),
    ];
    let run = JobGraph::named("run-7");
    test.create(&run, &JobGraphState::new(jobs, 2, &ci, "GraphEnded").unwrap()).await;
    test.send(&run, JobGraphMsg::Start).await;
    for _ in 0..2 {
        assert_eq!(test.system().run_due_turns(1).await.unwrap(), 1, "the start, then the first dispatch");
    }
    let written = test.state_json(&run).await.unwrap();
    assert!(written["jobs"][0]["attempts"][0]["dispatchedAt"].is_string(), "{written}");
    assert!(written["jobs"][1]["attempts"][0]["dispatchedAt"].is_null(), "{written}");
    assert_state_sample::<JobGraphState>(&written);
    test.run_until_idle().await;
    for job in ["build", "lint", "test"] {
        let attempt = 1;
        let result = JobGraphMsg::Result {
            job: job.into(),
            attempt,
            outcome: JobOutcome::Succeeded,
            output: Some(json!({"job": job})),
            reason: None,
        };
        test.send(&run, result).await;
        test.run_until_idle().await;
    }
    let written = test.state_json(&run).await.unwrap();
    assert_eq!(written["status"], "succeeded", "{written}");
    assert_state_sample::<JobGraphState>(&written);

    let jobs = vec![
        GraphJob::new("build", &ci, "Build", json!({})).unwrap(),
        GraphJob::new("test", &ci, "Build", json!({})).unwrap().with_needs(["build"]),
    ];
    let failing = JobGraph::named("run-8");
    test.create(&failing, &JobGraphState::new(jobs, 2, &ci, "GraphEnded").unwrap()).await;
    test.send(&failing, JobGraphMsg::Start).await;
    test.run_until_idle().await;
    let result = JobGraphMsg::Result {
        job: "build".into(),
        attempt: 1,
        outcome: JobOutcome::Failed,
        output: None,
        reason: None,
    };
    test.send(&failing, result).await;
    test.run_until_idle().await;
    let written = test.state_json(&failing).await.unwrap();
    assert_eq!((&written["status"], &written["jobs"][1]["status"]), (&json!("failed"), &json!("skipped")), "{written}");
    assert_state_sample::<JobGraphState>(&written);

    let jobs = vec![
        GraphJob::new("build", &ci, "Build", json!({})).unwrap().with_cancel_type("CancelBuild"),
        GraphJob::new("test", &ci, "Build", json!({})).unwrap().with_needs(["build"]),
    ];
    let cancelled = JobGraph::named("run-9");
    test.create(&cancelled, &JobGraphState::new(jobs, 2, &ci, "GraphEnded").unwrap()).await;
    test.send(&cancelled, JobGraphMsg::Start).await;
    test.run_until_idle().await;
    test.send(&cancelled, JobGraphMsg::Cancel { job: None }).await;
    test.run_until_idle().await;
    let written = test.state_json(&cancelled).await.unwrap();
    assert_eq!(written["status"], "cancelled", "{written}");
    assert_eq!(written["jobs"][0]["attempts"][0]["outcome"], "cancelled", "{written}");
    assert_state_sample::<JobGraphState>(&written);

    test.send(&cancelled, JobGraphMsg::Retry { job: "build".into() }).await;
    test.run_until_idle().await;
    let written = test.state_json(&cancelled).await.unwrap();
    assert_eq!((&written["status"], &written["ends"]), (&json!("running"), &json!(1)), "{written}");
    assert_eq!(written["jobs"][0]["attempts"][1]["attempt"], 2, "{written}");
    assert_state_sample::<JobGraphState>(&written);
    let result = JobGraphMsg::Result {
        job: "build".into(),
        attempt: 2,
        outcome: JobOutcome::Succeeded,
        output: None,
        reason: None,
    };
    test.send(&cancelled, result).await;
    test.run_until_idle().await;
    let written = test.state_json(&cancelled).await.unwrap();
    assert_eq!((&written["status"], &written["ends"]), (&json!("cancelled"), &json!(2)), "{written}");
    assert_state_sample::<JobGraphState>(&written);
}

/// A family of a subscriber of the node-down topic: it declares `NodeDown` with the payload of the crate.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum OnCallMsg {
    /// A node row was seen dead.
    NodeDown(NodeDown),
}

#[test]
fn a_node_down_is_written_in_camel_case_without_absent_details_and_passes_a_receivers_samples() {
    let all = json!({
        "type": "NodeDown", "node": "web-1", "startedAt": "2026-11-16T08:00:00Z", "lastSeen": "2026-11-16T09:00:00.500Z",
        "detectedAt": "2026-11-16T09:02:00.500Z", "hostname": "web-1.internal", "cicadaVersion": "0.20.2", "label": "shop"
    });
    let OnCallMsg::NodeDown(down) = serde_json::from_value::<OnCallMsg>(all.clone()).unwrap();
    assert_eq!(json_of(OnCallMsg::NodeDown(down.clone())), all);
    assert_message_sample::<OnCallMsg>(&all);
    let mut bare = down;
    (bare.hostname, bare.cicada_version, bare.label) = (None, None, None);
    let written = json_of(OnCallMsg::NodeDown(bare));
    assert_eq!(
        written.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["type", "node", "startedAt", "lastSeen", "detectedAt"]
    );
    assert_message_sample::<OnCallMsg>(&written);
    let mut blank = all.clone();
    blank["node"] = json!("");
    assert!(serde_json::from_value::<OnCallMsg>(blank).is_err(), "a node id is never blank");
    let mut late = all;
    late["detectedAt"] = json!("soon");
    assert!(serde_json::from_value::<OnCallMsg>(late).is_err());
}

#[test]
fn a_node_down_monitor_state_is_written_in_camel_case_passes_its_samples_and_refuses_invalid_states() {
    let topic = json!({"topic": {"name": "nodes"}});
    let with = |extra: Value| {
        let mut json = topic.clone();
        json.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json
    };
    let written = json_of(NodeDownMonitorState::new(Topic::named("nodes")).unwrap());
    let empty = json!({"alerted": {}, "armed": null, "nextPollAt": null, "lastCheckedAt": null, "lastProblem": null});
    assert_eq!(written, with(empty));
    assert_state_sample::<NodeDownMonitorState>(&written);
    assert_state_sample::<NodeDownMonitorState>(&topic);
    let at = "2026-11-16T09:00:00Z";
    let mark = json!({"startedAt": at, "lastSeen": at});
    let full = with(json!({"alerted": {"web-1": mark}, "armed": "p1", "nextPollAt": at, "lastCheckedAt": at,
                            "lastProblem": "timeout"}));
    assert_state_sample::<NodeDownMonitorState>(&full);
    for invalid in [
        json!({}),
        json!({"topic": "cicada.topic/nodes"}),
        with(json!({"armed": "p1"})),
        with(json!({"nextPollAt": at})),
        with(json!({"alerted": {"web-1": {"startedAt": "2026-11-16T10:00:00Z", "lastSeen": at}}})),
        with(json!({"alerted": {"web-1": {"startedAt": at}}})),
        with(json!({"lastProblem": "down"})),
        with(json!({"lastCheckedAt": "soon"})),
    ] {
        assert!(serde_json::from_value::<NodeDownMonitorState>(invalid.clone()).is_err(), "{invalid}");
    }
}

#[test]
fn a_heartbeat_watch_state_is_written_in_camel_case_passes_its_samples_and_refuses_invalid_states() {
    let mut state = HeartbeatWatchState::new(
        std::time::Duration::from_secs(90_000),
        &worker("a"),
        WorkerMsg::Note { text: "n".into() },
    )
    .unwrap();
    let settings =
        json!({"silence": "PT25H", "target": "worker/a", "alarm": {"type": "Note", "payload": {"text": "n"}}});
    let with = |extra: Value| {
        let mut json = settings.clone();
        json.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json
    };
    let written = json_of(&state);
    assert_eq!(written, with(json!({"retry": null, "status": "waiting", "lastBeatAt": null, "armed": null})));
    assert_state_sample::<HeartbeatWatchState>(&written);
    assert_state_sample::<HeartbeatWatchState>(&settings);
    state.retry = Some(RetryPolicy::new(2, Backoff::fixed(std::time::Duration::from_secs(10)).unwrap()).unwrap());
    state.status = HeartbeatStatus::Alive;
    state.last_beat_at = Some("2026-11-13T02:00:00Z".parse().unwrap());
    state.armed = Some(MessageId::new("e1").unwrap());
    let fixed = json!({"maxAttempts": 2, "backoff": {"kind": "fixed", "delay": "PT10S"}});
    let at = "2026-11-13T02:00:00Z";
    assert_eq!(json_of(&state), with(json!({"retry": fixed, "status": "alive", "lastBeatAt": at, "armed": "e1"})));
    assert_state_sample::<HeartbeatWatchState>(&json_of(&state));
    assert_state_sample::<HeartbeatWatchState>(&with(json!({"status": "silent", "lastBeatAt": at})));
    for invalid in [
        with(json!({"silence": "PT0S"})),
        with(json!({"silence": "P365001D"})),
        with(json!({"silence": 90000.5})),
        with(json!({"target": "not an address"})),
        with(json!({"alarm": {"type": "Note"}})),
        with(json!({"status": "asleep"})),
        with(json!({"lastBeatAt": at})),
        with(json!({"armed": "e1"})),
        with(json!({"status": "alive", "lastBeatAt": at})),
        with(json!({"status": "silent", "lastBeatAt": at, "armed": "e1"})),
        with(json!({"status": "silent"})),
        with(json!({"status": "silent", "lastBeatAt": "soon"})),
        with(json!({"status": "silent", "lastBeatAt": "9999-12-31T23:00:00Z"})),
        with(json!({"retry": {"maxAttempts": 0, "backoff": fixed["backoff"]}})),
        json!({"silence": "PT25H", "target": "worker/a"}),
    ] {
        assert!(serde_json::from_value::<HeartbeatWatchState>(invalid.clone()).is_err(), "{invalid}");
    }
}

#[test]
fn an_event_state_is_written_as_its_list_passes_its_samples_and_refuses_invalid_states() {
    let empty = json_of(EventState::default());
    assert_eq!(empty, json!({"flows": []}));
    assert_state_sample::<EventState>(&empty);
    assert_state_sample::<EventState>(&json!({}));
    let populated = json!({"flows": ["shop.email", "shop.fulfil"]});
    assert_state_sample::<EventState>(&populated);
    let held: EventState = serde_json::from_value(populated.clone()).unwrap();
    assert_eq!(json_of(&held), populated, "in subscription order");
    let full: Vec<String> = (0..100).map(|i| format!("shop.flow{i}")).collect();
    assert_state_sample::<EventState>(&json!({ "flows": full }));
    let over: Vec<String> = (0..101).map(|i| format!("shop.flow{i}")).collect();
    for invalid in [
        json!({ "flows": over }),
        json!({"flows": ["shop.email", "shop.email"]}),
        json!({"flows": ["Shop Email"]}),
        json!({"flows": [""]}),
        json!({"flows": "shop.email"}),
        json!({"flows": null}),
    ] {
        assert!(serde_json::from_value::<EventState>(invalid.clone()).is_err(), "{invalid}");
    }
}

#[test]
fn a_batcher_state_is_written_in_camel_case_passes_its_samples_and_refuses_invalid_states() {
    let second = std::time::Duration::from_secs(1);
    let state = BatcherState::new(&worker("a"), "Items", 3, 10 * second).unwrap();
    let written = json_of(&state);
    let settings = json!({"target": "worker/a", "messageType": "Items", "maxItems": 3, "maxWait": "PT10S"});
    let mut full = settings.clone();
    full.as_object_mut()
        .unwrap()
        .extend(json!({"retry": null, "items": [], "firstAt": null, "armed": null}).as_object().unwrap().clone());
    assert_eq!(written, full);
    assert_state_sample::<BatcherState>(&written);
    assert_state_sample::<BatcherState>(&settings);
    let with = |extra: Value| {
        let mut json = settings.clone();
        json.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json
    };
    let fixed = json!({"maxAttempts": 2, "backoff": {"kind": "fixed", "delay": "PT10S"}});
    let at = "2026-11-13T02:00:00Z";
    assert_state_sample::<BatcherState>(&with(
        json!({"retry": fixed, "items": [1, null], "firstAt": at, "armed": "f1"}),
    ));
    assert_state_sample::<BatcherState>(&with(json!({"items": [{"a": 1}], "firstAt": at})));
    for invalid in [
        with(json!({"maxItems": 0})),
        with(json!({"maxItems": 1001})),
        with(json!({"maxWait": "PT0S"})),
        with(json!({"maxWait": "P365001D"})),
        with(json!({"messageType": ""})),
        with(json!({"messageType": "I".repeat(201)})),
        with(json!({"target": "not an address"})),
        with(json!({"items": [1, 2, 3], "firstAt": at})),
        with(json!({"items": [1]})),
        with(json!({"firstAt": at})),
        with(json!({"armed": "f1"})),
        with(json!({"items": [1], "firstAt": "soon"})),
        with(json!({"retry": {"maxAttempts": 0, "backoff": fixed["backoff"]}})),
        json!({"target": "worker/a", "messageType": "Items", "maxItems": 3}),
    ] {
        assert!(serde_json::from_value::<BatcherState>(invalid.clone()).is_err(), "{invalid}");
    }
}

#[test]
fn a_debouncer_state_is_written_in_camel_case_passes_its_samples_and_refuses_invalid_states() {
    let second = std::time::Duration::from_secs(1);
    let state = DebouncerState::new(2 * second, 5 * second).unwrap();
    let written = json_of(&state);
    assert_eq!(written, json!({"quiet": "PT2S", "maxWait": "PT5S", "pending": null, "firstAt": null, "armed": null}));
    assert_state_sample::<DebouncerState>(&written);
    assert_state_sample::<DebouncerState>(&json!({"quiet": "PT2S", "maxWait": "PT5S"}));
    let pending = json!({
        "to": "worker/a",
        "message": {"type": "Note", "payload": {"text": "n"}},
        "retry": {"maxAttempts": 2, "backoff": {"kind": "fixed", "delay": "PT10S"}},
        "correlationId": "c"
    });
    let kept = json!({"quiet": "PT2S", "maxWait": "PT5S", "pending": pending, "firstAt": "2026-11-13T02:00:00Z",
        "armed": "f1"});
    assert_state_sample::<DebouncerState>(&kept);
    assert_state_sample::<DebouncerState>(&json!(
        {"quiet": "PT1S", "maxWait": "PT1S", "pending": {"to": "worker/a", "message": {"type": "Note", "payload": {}}},
            "firstAt": "2026-11-13T02:00:00Z"}
    ));
    for invalid in [
        json!({"quiet": "PT0S", "maxWait": "PT5S"}),
        json!({"quiet": "PT5S", "maxWait": "PT2S"}),
        json!({"quiet": "PT1S", "maxWait": "P365001D"}),
        json!({"quiet": "PT2S"}),
        json!({"quiet": 2.5, "maxWait": "PT5S"}),
        json!({"quiet": "PT2S", "maxWait": "PT5S", "pending": pending}),
        json!({"quiet": "PT2S", "maxWait": "PT5S", "firstAt": "2026-11-13T02:00:00Z"}),
        json!({"quiet": "PT2S", "maxWait": "PT5S", "armed": "f1"}),
        json!({"quiet": "PT2S", "maxWait": "PT5S", "pending": {"to": "worker/a"}, "firstAt": "2026-11-13T02:00:00Z"}),
        json!({"quiet": "PT2S", "maxWait": "PT5S", "pending": pending, "firstAt": "soon"}),
    ] {
        assert!(serde_json::from_value::<DebouncerState>(invalid.clone()).is_err(), "{invalid}");
    }
}

#[test]
fn a_rate_limiter_state_is_written_in_camel_case_passes_its_samples_and_refuses_invalid_settings() {
    let second = std::time::Duration::from_secs(1);
    let state = RateLimiterState::new(2, second, 2, second).unwrap();
    let written = json_of(&state);
    assert_eq!(written, json!({"count": 2, "period": "PT1S", "burst": 2, "maxDelay": "PT1S", "idleAt": null}));
    assert_state_sample::<RateLimiterState>(&written);
    assert_state_sample::<RateLimiterState>(&json!({"count": 2, "period": "PT1S", "burst": 2, "maxDelay": "PT1S"}));
    assert_state_sample::<RateLimiterState>(&json!(
        {"count": 3, "period": "PT1M", "burst": 1, "maxDelay": "PT0S", "idleAt": "2026-11-13T02:00:00.333334Z"}
    ));
    for invalid in [
        json!({"count": 0, "period": "PT1S", "burst": 1, "maxDelay": "PT1S"}),
        json!({"count": 1, "period": "PT1S", "burst": 0, "maxDelay": "PT1S"}),
        json!({"count": 1, "period": "PT0S", "burst": 1, "maxDelay": "PT1S"}),
        json!({"count": 1, "period": "PT1S", "burst": 1, "maxDelay": "P365001D"}),
        json!({"count": 1, "period": "PT1S", "burst": 1, "maxDelay": "PT1S", "idleAt": "soon"}),
        json!({"count": 1, "period": 1000.5, "burst": 1, "maxDelay": "PT1S"}),
        json!({"period": "PT1S", "burst": 1, "maxDelay": "PT1S"}),
    ] {
        assert!(serde_json::from_value::<RateLimiterState>(invalid.clone()).is_err(), "{invalid}");
    }
}

#[test]
fn a_scheduler_state_built_by_new_is_written_in_camel_case_and_passes_its_sample() {
    let mut state =
        SchedulerState::new(Schedule::daily(2, 0).unwrap(), &worker("a"), WorkerMsg::Note { text: "n".into() })
            .unwrap();
    let written = json_of(&state);
    assert_eq!(
        written,
        json!({
            "schedule": {"type": "daily", "hour": 2, "minute": 0},
            "target": "worker/a",
            "message": {"type": "Note", "payload": {"text": "n"}},
            "retry": null,
            "nextRun": null,
            "armedTick": null,
            "runs": 0,
            "lastRun": null
        })
    );
    assert_state_sample::<SchedulerState>(&written);
    state.retry = Some(RetryPolicy::new(2, Backoff::fixed(std::time::Duration::from_secs(10)).unwrap()).unwrap());
    assert_state_sample::<SchedulerState>(&json_of(&state));
    assert_state_sample::<SchedulerState>(&json!({
        "schedule": {"type": "every", "seconds": 60},
        "target": "worker/a",
        "message": {"type": "Note", "payload": {"text": "n"}}
    }));
}

#[test]
fn a_supervisor_state_built_by_the_helpers_is_written_in_camel_case_and_passes_its_sample() {
    let child = Child::new(&worker("a"), &WorkerState::default()).unwrap().start(WorkerMsg::Begin).unwrap();
    let state = SupervisorState::new().child(child).child(Child::new(&worker("b"), &WorkerState::default()).unwrap());
    let written = json_of(&state);
    assert_eq!(
        written,
        json!({
            "children": {
                "worker/a": {
                    "state": {"n": 0, "log": []},
                    "start": {"type": "Begin", "payload": {}},
                    "running": false,
                    "givenUp": false,
                    "restarts": []
                },
                "worker/b": {"state": {"n": 0, "log": []}, "running": false, "givenUp": false, "restarts": []}
            },
            "maxRestarts": 3,
            "withinSeconds": 60
        })
    );
    assert_state_sample::<SupervisorState>(&written);
    assert_state_sample::<SupervisorState>(&json!({"children": {}}));
    assert_state_sample::<DeadLettersState>(&json!({"letters": {}}));
    assert_state_sample::<TopicState>(&json!({"subscribers": []}));
}

/// The states that the actors write in a run, with a restart, a given-up child, a redriven letter, subscribers and a
/// scheduler that delivered.
#[tokio::test(start_paused = true)]
async fn the_states_the_actors_write_pass_their_samples() {
    let test = TestActors::builder()
        .with(|node| {
            node.host(SupervisorActor)
                .host(DeadLettersActor::default())
                .host(TopicActor)
                .host(SchedulerActor)
                .host(RateLimiterActor)
                .host(DebouncerActor)
                .host(BatcherActor)
                .host(EventActor)
                .host(HeartbeatWatchActor)
                .host(NodeDownMonitorActor::new(FixedSample::default()))
                .host(WorkerActor)
        })
        .build()
        .await
        .unwrap();
    test.create(&DeadLetters::default(), &DeadLettersState::default()).await;
    test.system().watch(&WatchTarget::Every, &addr(&DeadLetters::default())).await.unwrap();
    let sup = Supervisor::named("s");
    let children = SupervisorState::new()
        .child(Child::new(&worker("a"), &WorkerState::default()).unwrap().start(WorkerMsg::Begin).unwrap())
        .child(Child::new(&worker("b"), &WorkerState::default()).unwrap());
    test.create(&sup, &children).await;
    test.send(&sup, SupervisorMsg::Start).await;
    test.run_until_idle().await;
    test.send(&worker("a"), WorkerMsg::Fail).await;
    test.run_until_idle().await;
    test.send(&worker("b"), WorkerMsg::Poison).await;
    test.send(&worker("b"), WorkerMsg::Work).await;
    test.run_until_idle().await;
    let written = test.state_json(&sup).await.unwrap();
    assert_eq!(written["children"]["worker/a"]["restarts"].as_array().unwrap().len(), 1, "{written}");
    assert_eq!(written["children"]["worker/b"]["givenUp"], true, "{written}");
    assert!(written["children"]["worker/b"]["lastError"].is_string(), "{written}");
    assert_state_sample::<SupervisorState>(&written);

    let letters: DeadLettersState = test.state(&DeadLetters::default()).await;
    let first = letters.letters.keys().next().unwrap().clone();
    test.send(&DeadLetters::default(), DeadLettersMsg::Redrive { message_id: first.clone() }).await;
    test.run_until_idle().await;
    let written = test.state_json(&DeadLetters::default()).await.unwrap();
    let letter = &written["letters"][first.as_str()];
    for key in ["actor", "messageType", "payload", "correlationId", "from", "error", "cause", "attempts", "recordedAt"]
    {
        assert!(letter.get(key).is_some(), "{key} in {letter}");
    }
    assert!(letter.get("redrivenAs").is_some() || letter.get("redriveError").is_some(), "{letter}");
    assert_state_sample::<DeadLettersState>(&written);

    let topic = Topic::named("orders");
    test.create(&topic, &TopicState::default()).await;
    test.send(&topic, TopicMsg::subscribe(addr(&worker("a")))).await;
    test.run_until_idle().await;
    let written = test.state_json(&topic).await.unwrap();
    assert_eq!(written, json!({"subscribers": ["worker/a"]}));
    assert_state_sample::<TopicState>(&written);
    let retry = RetryPolicy::new(3, Backoff::fixed(std::time::Duration::from_secs(5)).unwrap()).unwrap();
    test.send(&topic, TopicMsg::subscribe_with_retry(addr(&worker("b")), retry)).await;
    test.run_until_idle().await;
    let written = test.state_json(&topic).await.unwrap();
    let policy = json!({"maxAttempts": 3, "backoff": {"kind": "fixed", "delay": "PT5S"}});
    assert_eq!(
        written,
        json!({"subscribers": ["worker/a", "worker/b"], "retries": [{"subscriber": "worker/b", "retry": policy}]})
    );
    assert_state_sample::<TopicState>(&written);

    let nightly = Scheduler::named("nightly");
    let state =
        SchedulerState::new(Schedule::every(60).unwrap(), &worker("a"), WorkerMsg::Note { text: "n".into() }).unwrap();
    test.create(&nightly, &state).await;
    test.send(&nightly, SchedulerMsg::Start).await;
    test.advance_time_by(std::time::Duration::from_secs(60)).await;
    let written = test.state_json(&nightly).await.unwrap();
    for key in ["nextRun", "armedTick", "lastRun"] {
        assert!(written[key].is_string(), "{key} in {written}");
    }
    assert_eq!(written["runs"], 1, "{written}");
    assert_state_sample::<SchedulerState>(&written);

    let api = RateLimiter::named("api");
    let second = std::time::Duration::from_secs(1);
    test.create(&api, &RateLimiterState::new(3, second, 1, second).unwrap()).await;
    test.send(&api, RateLimiterMsg::submit(&worker("a"), WorkerMsg::Note { text: "n".into() }, None).unwrap()).await;
    test.run_until_idle().await;
    let written = test.state_json(&api).await.unwrap();
    assert!(written["idleAt"].is_string(), "{written}");
    assert_state_sample::<RateLimiterState>(&written);

    let deb = Debouncer::named("d");
    test.create(&deb, &DebouncerState::new(second, 5 * second).unwrap()).await;
    let submit = DebouncerMsg::submit(&worker("a"), WorkerMsg::Note { text: "n".into() }, None).unwrap();
    test.send_with(&deb, submit, SendOptions::new().correlation_id("c")).await;
    test.run_until_idle().await;
    let written = test.state_json(&deb).await.unwrap();
    for key in ["firstAt", "armed"] {
        assert!(written[key].is_string(), "{key} in {written}");
    }
    assert_eq!(written["pending"]["correlationId"], "c", "{written}");
    assert_state_sample::<DebouncerState>(&written);
    test.advance_time_by(second).await;
    let written = test.state_json(&deb).await.unwrap();
    assert_eq!(written, json!({"quiet": "PT1S", "maxWait": "PT5S", "pending": null, "firstAt": null, "armed": null}));
    assert_state_sample::<DebouncerState>(&written);

    let bat = Batcher::named("b");
    let mut state = BatcherState::new(&worker("a"), "Items", 3, second).unwrap();
    state.retry = Some(RetryPolicy::new(2, Backoff::fixed(second).unwrap()).unwrap());
    test.create(&bat, &state).await;
    test.send(&bat, BatcherMsg::add(json!({"row": 1})).unwrap()).await;
    test.send(&bat, BatcherMsg::add(()).unwrap()).await;
    test.run_until_idle().await;
    let written = test.state_json(&bat).await.unwrap();
    for key in ["firstAt", "armed"] {
        assert!(written[key].is_string(), "{key} in {written}");
    }
    assert_eq!(written["items"], json!([{"row": 1}, null]), "{written}");
    assert_state_sample::<BatcherState>(&written);
    test.advance_time_by(second).await;
    let written = test.state_json(&bat).await.unwrap();
    assert_eq!((written["items"].clone(), written["armed"].clone()), (json!([]), Value::Null), "{written}");
    assert_state_sample::<BatcherState>(&written);

    let event = Event::named("e");
    test.create(&event, &EventState::default()).await;
    for flow in ["shop.email", "shop.fulfil", "shop.email"] {
        test.send(&event, EventMsg::Subscribe { flow: flow.into() }).await;
    }
    test.send(&event, EventMsg::Unsubscribe { flow: "shop.email".into() }).await;
    test.run_until_idle().await;
    let written = test.state_json(&event).await.unwrap();
    assert_eq!(written, json!({"flows": ["shop.fulfil"]}));
    assert_state_sample::<EventState>(&written);

    let watch = HeartbeatWatch::named("import");
    let mut state = HeartbeatWatchState::new(second, &worker("a"), WorkerMsg::Note { text: "silent".into() }).unwrap();
    state.retry = Some(RetryPolicy::new(2, Backoff::fixed(second).unwrap()).unwrap());
    test.create(&watch, &state).await;
    test.send(&watch, HeartbeatWatchMsg::Beat).await;
    test.run_until_idle().await;
    let written = test.state_json(&watch).await.unwrap();
    assert_eq!(written["status"], "alive", "{written}");
    for key in ["lastBeatAt", "armed"] {
        assert!(written[key].is_string(), "{key} in {written}");
    }
    assert_state_sample::<HeartbeatWatchState>(&written);
    test.advance_time_by(second).await;
    let written = test.state_json(&watch).await.unwrap();
    assert_eq!((written["status"].clone(), written["armed"].clone()), (json!("silent"), Value::Null), "{written}");
    assert!(written["lastBeatAt"].is_string(), "{written}");
    assert_state_sample::<HeartbeatWatchState>(&written);

    // A monitor that alerts a row dead at two checks, then reads nothing: the third check keeps `alerted` and adds
    // `lastProblem`.
    let nodes = Topic::named("nodes");
    test.create(&nodes, &TopicState::default()).await;
    test.create(&NodeDownMonitor, &NodeDownMonitorState::new(nodes).unwrap()).await;
    test.send(&NodeDownMonitor, NodeDownMonitorMsg::Rearm).await;
    test.run_until_idle().await;
    test.advance_time_by(10 * second).await;
    let written = test.state_json(&NodeDownMonitor).await.unwrap();
    assert_eq!(written["alerted"]["web-1"]["lastSeen"], "2025-12-31T23:50:00Z", "{written}");
    for key in ["armed", "nextPollAt", "lastCheckedAt"] {
        assert!(written[key].is_string(), "{key} in {written}");
    }
    assert_state_sample::<NodeDownMonitorState>(&written);
    test.advance_time_by(10 * second).await;
    let written = test.state_json(&NodeDownMonitor).await.unwrap();
    assert_eq!(written["lastProblem"], "unavailable", "{written}");
    assert!(written["alerted"]["web-1"].is_object(), "{written}");
    assert_state_sample::<NodeDownMonitorState>(&written);
}

/// A source that gives a sample with a dead row `web-1` twice, then fails.
#[derive(Default)]
struct FixedSample(std::sync::Mutex<usize>);

impl NodeSnapshotSource for FixedSample {
    async fn snapshot(&self) -> Result<NodeSnapshot, NodeReadError> {
        let mut reads = self.0.lock().unwrap();
        *reads += 1;
        if *reads > 2 {
            return Err(NodeReadError("down".into()));
        }
        let at = |text: &str| text.parse().unwrap();
        let row = cicada::runtime::NodeInfo {
            id: cicada::store::NodeId::new("web-1").unwrap(),
            hosted: Vec::new(),
            started_at: at("2025-12-31T23:00:00Z"),
            last_seen: at("2025-12-31T23:50:00Z"),
            hostname: None,
            cicada_version: None,
            label: Some("shop".into()),
            settings: None,
            status: cicada::runtime::NodeHealth::Dead,
            running_turns: Vec::new(),
        };
        Ok(NodeSnapshot { as_of: at("2026-01-01T00:00:00Z"), nodes: vec![row] })
    }
}

/// The input of the test flow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
struct SignUp {
    /// The user who signs up.
    user: String,
}

/// The test flow, `test.sign-up`: an account, a minute's sleep, then a welcome.
struct SignUpFlow;

impl Flow for SignUpFlow {
    const TYPE: &'static str = "test.sign-up";
    type Input = SignUp;
    type Output = ();

    async fn run(&self, step: &mut cicada_actors::Step, input: SignUp) -> HandlerResult {
        let account: String =
            step.run("account", |key| async move { Ok::<_, HandlerError>(format!("{}@{key}", input.user)) }).await?;
        step.sleep("cool-off", std::time::Duration::from_secs(60)).await?;
        step.run("welcome", |_key| async move { Ok::<_, HandlerError>(account.len()) }).await?;
        Ok(())
    }
}

/// [`SignUpFlow`] with its version raised.
struct RaisedSignUpFlow;

impl Flow for RaisedSignUpFlow {
    const TYPE: &'static str = "test.sign-up";
    const VERSION: u32 = 2;
    type Input = SignUp;
    type Output = ();

    async fn run(&self, step: &mut cicada_actors::Step, input: SignUp) -> HandlerResult {
        SignUpFlow.run(step, input).await
    }
}

/// Scenarios: A host raises a flow's version; and An upgrade (ADR 0101, ADR 0106). A flow without a `VERSION` has
/// version 1 and Cicada's base version, 3 since 0.41.0; one with `VERSION = 2` has version 2 and the same base version.
#[test]
fn a_flow_has_its_version_and_cicadas_base_version() {
    let plain = contract_of::<FlowActor<SignUpFlow>>().unwrap();
    assert_eq!((plain.version(), plain.base_version(), plain.hash()), (1, 3, FLOW_HASH_OF_0_41_0));
    assert_ne!(plain.hash(), FLOW_HASH_OF_0_37_0, "the failed step changed it");
    assert_eq!(cicada_actors::flow::FLOW_VERSION, 3);
    let raised = contract_of::<FlowActor<RaisedSignUpFlow>>().unwrap();
    assert_eq!((raised.version(), raised.base_version()), (2, 3));
    assert_eq!(raised.to_json()["version"], json!(2));
    assert_ne!(raised.hash(), plain.hash());
    assert_eq!(version_problem(&plain, &raised), None, "a raise");
}

/// The hash of the test flow's contract since 0.41.0: the failed step and the signal of the journal, the fields
/// `tries`, `signals`, `mainFailed`, `failedStep` and `retries` of the state and `retry` of a reply, the messages
/// `Signal` and `Retry` and the base version 3 (ADR 0113), and the message a request keeps for a cancel (ADR 0116),
/// changed it from [`FLOW_HASH_OF_0_37_0`].
const FLOW_HASH_OF_0_41_0: &str = "sha256:40231750610c06aee080d4be4a52199256be03f41e902b9d0ff48e876ff8a187";

/// The hash of the test flow's contract from 0.37.0 through 0.40: the field `endedAt` of the state and the base version
/// 2 (ADR 0106) changed it from the hash of 0.35.0, `sha256:420fb5ec…`, which the message `Remove`, the field
/// `removesAt` of the state and the base version 1 (ADR 0101) changed it from the hash of 0.32.0, `sha256:2b4dc7d8…`,
/// which the field `rerun` of the state (ADR 0092) and the field `at` of each journal entry (ADR 0093) had changed from
/// the hash of 0.27.0, `sha256:20fc99d2…`, which the status `failed`, the fields `output` and `failure` (ADR 0080), and
/// the message `Start` and the fields `reply` and `replied` (ADR 0081) had changed from the hash of 0.18.0,
/// `sha256:6ab4427f…`.
const FLOW_HASH_OF_0_37_0: &str = "sha256:958295f1014770b3db6a8a46849eb428318d9055b4eba00c9e6b95769a1d0633";

/// A flow's contract is the host's: pinned with the actor tests, not in `docs/reference/contracts`. It holds the sleep
/// entry of the journal, so a flow that sleeps, as this one does since sleeps were added, has the fixture of before.
/// Its hash changed in 0.27.0, with the ends of a run (ADR 0080) and the start with a reply route (ADR 0081), in
/// 0.32.0, with the mark of a step that may have run (ADR 0092) and the time of each journal entry (ADR 0093), in
/// 0.35.0, with the removal after a keep (ADR 0101), in 0.37.0, with the end time of a run (ADR 0106), and in 0.41.0,
/// with the failed step of the journal, the attempts of a parallel step, signals and the retry of a run (ADR 0113), and
/// the message a request keeps for a cancel (ADR 0116).
#[test]
fn the_contract_of_a_test_flow_matches_its_fixture() {
    let contract = contract_of::<FlowActor<SignUpFlow>>().unwrap();
    assert_eq!(contract.type_name().as_str(), "test.sign-up");
    assert_eq!(contract.hash(), FLOW_HASH_OF_0_41_0);
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/contracts");
    let update = std::env::var(UPDATE_CONTRACTS_ENV).is_ok_and(|v| v == "true");
    if let Err(e) = check_references(&fixtures, std::slice::from_ref(&contract), update) {
        panic!("{e}");
    }
    let json = contract.to_json();
    let state = json["state"].to_string();
    for word in [
        "sleep",
        "until",
        "step",
        "result",
        "running",
        "done",
        "armed",
        "send",
        "wait",
        "cancelling",
        "cancelled",
        "failed",
        "output",
        "failure",
        "reply",
        "replied",
        "removesAt",
        "endedAt",
        "stepFailed",
        "permanent",
        "signal",
        "dropped",
        "mainFailed",
        "failedStep",
        "retries",
        "retry",
    ] {
        assert!(state.contains(&format!("\"{word}\"")), "{word} in {state}");
    }
    // Scenario: Required nullable values; and Schema bounds, in the schema a host registers.
    let required = |schema: &Value| schema["required"].as_array().unwrap().clone();
    assert_eq!(required(&json["messages"]["Reply"]), [json!("request"), json!("value")]);
    assert!(json["messages"]["Cancel"]["properties"].as_object().unwrap().is_empty());
    assert_eq!(required(&json["messages"]["Start"]), [json!("reply")]);
    assert_eq!(required(&json["messages"]["Signal"]), [json!("name"), json!("value")]);
    assert_eq!(json["messages"]["Signal"]["properties"]["name"]["maxLength"], 100);
    assert!(json["messages"]["Remove"]["properties"].as_object().unwrap().is_empty());
    assert!(json["messages"]["Retry"]["properties"].as_object().unwrap().is_empty());
    let defs = &json["state"]["$defs"];
    assert_eq!(required(&defs["FlowReply"]), [json!("request"), json!("value")]);
    assert_eq!(required(&defs["FlowSignal"]), [json!("name"), json!("value")]);
    let fields = &json["state"]["properties"];
    for (field, most) in [("journal", 1000), ("cleanup", 1000), ("replies", 2000), ("signals", 100)] {
        assert_eq!(fields[field]["maxItems"], most, "{field}");
    }
    let entries = defs["JournalEntry"]["oneOf"].as_array().unwrap();
    let kind = |name: &str| entries.iter().find(|e| e["properties"]["kind"]["const"] == name).unwrap().clone();
    let (send, wait) = (kind("send"), kind("wait"));
    assert_eq!(required(&send), [json!("kind"), json!("id"), json!("to"), json!("message")]);
    assert_eq!(send["properties"]["reply"]["default"], false);
    assert_eq!(required(&wait), [json!("kind"), json!("id"), json!("requests"), json!("mode")]);
    let requests = &wait["properties"]["requests"];
    assert_eq!((requests["minItems"].clone(), requests["maxItems"].clone()), (json!(1), json!(100)));
    assert_eq!(wait["properties"]["received"]["maxItems"], 100);
    for entry in [&send, &wait] {
        assert_eq!(entry["properties"]["id"]["pattern"], "^[A-Za-z0-9._~:-]+$");
        assert_eq!(entry["properties"]["id"]["maxLength"], 100);
    }
    let names = |def: &str| -> Vec<Value> {
        defs[def]["oneOf"].as_array().unwrap().iter().map(|v| v["const"].clone()).collect()
    };
    assert_eq!(
        names("FlowStatus"),
        [json!("running"), json!("cancelling"), json!("done"), json!("cancelled"), json!("failed")]
    );
    // The output's schema is the flow's output type, here `()`; the reason is at most 1000 characters.
    assert_eq!(fields["output"]["type"], "null", "{}", fields["output"]);
    assert_eq!(fields["failure"]["maxLength"], 1000);
    assert_eq!(names("CreateKind"), [json!("independent"), json!("child")]);
    assert_eq!(names("WaitMode"), [json!("all"), json!("first")]);
    assert_eq!(names("WaitOutcome"), [json!("received"), json!("timedOut")]);
    assert!(!contracts_dir().join("test.sign-up.json").exists(), "no fixed type name in the catalog");
}

#[test]
fn a_flow_state_is_written_in_camel_case_passes_its_samples_and_refuses_invalid_states() {
    type State = FlowState<SignUp>;
    let input = json!({"user": "u1"});
    let initial = json_of(FlowState::<_>::new(SignUp { user: "u1".into() }));
    let empty =
        json!({"input": input, "journal": [], "status": "running", "armed": null, "replies": [], "cleanup": []});
    assert_eq!(initial, empty);
    assert_state_sample::<State>(&initial);
    assert_state_sample::<State>(&json!({"input": input}));
    let account = json!({"kind": "step", "id": "account", "result": "u1@test.sign-up/u1/account"});
    let progress = json!({"input": input, "journal": [account], "status": "running", "armed": "next-message"});
    assert_state_sample::<State>(&progress);
    let notify = json!({"kind": "step", "id": "notify", "result": null});
    let wait = json!({"kind": "sleep", "id": "wait", "until": "2026-11-14T00:00:00Z"});
    let slept = json!({"input": input, "journal": [notify, wait]});
    assert_state_sample::<State>(&slept);
    let decoded: State = serde_json::from_value(slept.clone()).unwrap();
    let until = "2026-11-14T00:00:00Z".parse().unwrap();
    assert_eq!(decoded.journal[1], JournalEntry::Sleep { id: "wait".into(), until, at: None });
    let written = json!({"input": input, "journal": slept["journal"], "status": "running", "armed": null,
        "replies": [], "cleanup": []});
    assert_eq!(json_of(&decoded), written, "the sleep round-trips");
    let welcome = json!({"kind": "step", "id": "welcome", "result": 23});
    let done = json!({"input": input, "journal": [account, welcome], "status": "done", "armed": null});
    assert_state_sample::<State>(&done);
    assert_eq!(serde_json::from_value::<State>(done).unwrap().status, FlowStatus::Done);
    let removing = json!({"input": input, "status": "cancelled", "removesAt": "2027-01-11T10:00:00Z"});
    assert_state_sample::<State>(&removing);
    assert_eq!(json_of(serde_json::from_value::<State>(removing.clone()).unwrap())["removesAt"], removing["removesAt"]);
    let declined = json!({"kind": "stepFailed", "id": "charge", "error": "card declined", "permanent": true,
        "at": "2026-12-24T10:00:00Z"});
    let handled = json!({"input": input, "journal": [declined, notify]});
    assert_state_sample::<State>(&handled);
    let handled: State = serde_json::from_value(handled).unwrap();
    assert_eq!(json_of(&handled)["journal"][0], declined, "the failed step round-trips");
    assert!(handled.result::<Value>("charge").is_none(), "a failed step has no result");
    assert_eq!(handled.at("charge"), Some("2026-12-24T10:00:00Z".parse().unwrap()));
    let failed = json!({"input": input, "journal": [account, declined], "status": "failed",
        "failure": "card declined", "mainFailed": true, "failedStep": "charge", "retries": 1});
    assert_state_sample::<State>(&failed);
    let decoded: State = serde_json::from_value(failed.clone()).unwrap();
    assert_eq!((decoded.failed_step.as_deref(), decoded.retries), (Some("charge"), 1));
    for field in ["mainFailed", "failedStep", "retries"] {
        assert_eq!(json_of(&decoded)[field], failed[field], "{field} round-trips");
    }
    // A run whose child failed goes back to its wait, and marks the reply until it asks the child again.
    let ship =
        json!({"kind": "send", "id": "ship", "to": "ship/s1", "message": "m1", "create": "child", "reply": true});
    let end = |kind: &str| json!({"type": kind, "run": "ship/s1", "reason": "no address"});
    let waited = json!({"kind": "wait", "id": "shipped", "requests": ["m1"], "mode": "all", "until": null,
        "outcome": "received", "received": ["m1"]});
    let child_failed = |kind: &str| {
        json!({"input": input, "journal": [ship, waited], "status": "failed", "failure": "not shipped",
            "mainFailed": true, "failedStep": "shipped", "replies": [{"request": "m1", "value": end(kind)}]})
    };
    assert_state_sample::<State>(&child_failed("FlowFailed"));
    let why = serde_json::from_value::<State>(child_failed("FlowDone")).unwrap_err().to_string();
    assert!(why.contains("`shipped` is no failed step"), "{why}");
    let marked = json!({"input": input, "journal": [ship], "retries": 1,
        "replies": [{"request": "m1", "value": end("FlowFailed"), "retry": true}]});
    assert_state_sample::<State>(&marked);
    assert_eq!(json_of(serde_json::from_value::<State>(marked.clone()).unwrap())["replies"], marked["replies"]);
    // Three signal entries of one name, and a kept signal.
    let took = json!({"kind": "signal", "id": "approval", "until": null, "outcome": "received", "value": {"ok": true},
        "at": "2026-12-24T10:00:00Z"});
    let late = json!({"kind": "signal", "id": "approval", "until": "2026-12-24T11:00:00Z", "outcome": "timedOut"});
    let waits = json!({"kind": "signal", "id": "approval", "until": null, "outcome": null,
        "dropped": "missing field `ok`"});
    let signals = json!([{"name": "plan", "value": null}]);
    let signalled = json!({"input": input, "journal": [took, late, waits], "signals": signals});
    assert_state_sample::<State>(&signalled);
    let decoded: State = serde_json::from_value(signalled.clone()).unwrap();
    assert_eq!(json_of(&decoded)["journal"], signalled["journal"], "signals round-trip");
    assert_eq!(json_of(&decoded)["signals"], signals);
    assert_eq!(decoded.open_wait().map(|entry| entry.id()), Some("approval"));
    let bare = json!({"input": input, "journal": [{"kind": "signal", "id": "approval"}], "status": "running"});
    assert_state_sample::<State>(&bare);
    assert!(serde_json::from_value::<State>(bare).unwrap().open_wait().is_some(), "absent: open, without a deadline");
    let sent = json!({"kind": "send", "id": "start", "to": "jobs/j1", "message": "m1", "create": "child"});
    let asked = json!({"kind": "send", "id": "ask", "to": "jobs/j1", "message": "m2", "create": null, "reply": true});
    let waited = json!({"kind": "wait", "id": "answer", "requests": ["m2"], "mode": "all", "until": null,
        "outcome": "received", "received": ["m2"]});
    let replies = json!([{"request": "m2", "value": null}]);
    assert_state_sample::<State>(&json!({"input": input, "journal": [sent, asked, waited], "replies": replies}));
    let open = json!({"kind": "wait", "id": "answer", "requests": ["m2"], "mode": "first"});
    let interrupted = json!({"input": input, "journal": [asked, open], "status": "cancelling", "armed": "m3",
        "cleanup": [{"kind": "wait", "id": "answer", "requests": ["m2"], "mode": "all", "until": "2026-11-14T00:00:00Z",
            "outcome": "timedOut"}]});
    assert_state_sample::<State>(&interrupted);

    let many: Vec<Value> = (0..1001).map(|i| json!({"kind": "step", "id": format!("s{i}"), "result": i})).collect();
    let entry = |entry: Value| json!({"input": input, "journal": [entry]});
    for invalid in [
        json!({}),
        json!({"input": {"user": 1}}),
        json!({"input": input, "journal": [account, account]}),
        json!({"input": input, "journal": [notify, {"kind": "sleep", "id": "notify", "until": "2026-11-14T00:00:00Z"}]}),
        entry(json!({"kind": "step", "id": "a/b", "result": 1})),
        entry(json!({"kind": "step", "id": "", "result": 1})),
        entry(json!({"kind": "step", "id": "x".repeat(101), "result": 1})),
        entry(json!({"kind": "step", "id": "a"})),
        entry(json!({"kind": "stepFailed", "id": "a", "error": "why"})),
        entry(json!({"kind": "stepFailed", "id": "a", "permanent": true})),
        json!({"input": input, "journal": [account, {"kind": "stepFailed", "id": "account", "error": "e", "permanent": false}]}),
        entry(json!({"kind": "wait", "id": "a"})),
        entry(json!({"kind": "signal", "id": "a b"})),
        entry(json!({"kind": "signal", "id": "a", "value": 1})),
        entry(json!({"kind": "signal", "id": "a", "outcome": "timedOut"})),
        entry(json!({"kind": "signal", "id": "a", "until": "+10000-01-01T00:00:00Z"})),
        json!({"input": input, "journal": [waits, notify]}),
        json!({"input": input, "journal": [account, {"kind": "signal", "id": "account"}]}),
        json!({"input": input, "journal": [took, {"kind": "step", "id": "approval", "result": 1}]}),
        json!({"input": input, "journal": [waits], "status": "done"}),
        json!({"input": input, "signals": [{"name": "a"}]}),
        json!({"input": input, "signals": [{"name": "a b", "value": 1}]}),
        json!({"input": input, "signals": vec![json!({"name": "a", "value": 1}); 101]}),
        entry(json!({"kind": "sleep", "id": "a", "until": "soon"})),
        entry(json!({"kind": "sleep", "id": "a", "until": "+10000-01-01T00:00:00Z"})),
        json!({"input": input, "journal": many}),
        json!({"input": input, "status": "paused"}),
        json!({"input": input, "mainFailed": true}),
        json!({"input": input, "journal": [declined], "failedStep": "charge"}),
        json!({"input": input, "journal": [account], "status": "failed", "failure": "why", "mainFailed": true,
            "failedStep": "account"}),
        json!({"input": input, "status": "done", "armed": "m1"}),
        json!({"input": input, "journal": [asked], "replies": [{"request": "m2"}]}),
        entry(json!({"kind": "wait", "id": "w", "requests": ["m2"]})),
        entry(json!({"kind": "send", "id": "s", "to": "jobs/j1"})),
        json!({"input": input, "cleanup": [notify]}),
    ] {
        assert!(serde_json::from_value::<State>(invalid.clone()).is_err(), "{invalid}");
    }
}

#[test]
fn a_flow_message_and_saved_results_read_back() {
    assert_eq!(json_of(FlowMsg::Continue), json!({"type": "Continue"}));
    assert_message_sample::<FlowMsg>(&json!({"type": "Continue"}));
    assert_message_sample::<FlowMsg>(&json!({"type": "Reply", "request": "m1", "value": null}));
    assert_message_sample::<FlowMsg>(&json!({"type": "Reply", "request": "m1", "value": {"ok": [1]}}));
    assert_message_sample::<FlowMsg>(&json!({"type": "Cancel"}));
    assert_message_sample::<FlowMsg>(&json!({"type": "Signal", "name": "approval", "value": {"ok": true}}));
    assert_message_sample::<FlowMsg>(&json!({"type": "Signal", "name": "approval", "value": null}));
    assert!(cicada::message::decode::<FlowMsg>("Signal", &json!({"name": "a"})).is_err(), "a missing value");
    assert_eq!(json_of(FlowMsg::Remove), json!({"type": "Remove"}));
    assert_message_sample::<FlowMsg>(&json!({"type": "Remove"}));
    assert_eq!(json_of(FlowMsg::Retry), json!({"type": "Retry"}));
    assert_message_sample::<FlowMsg>(&json!({"type": "Retry"}));
    assert!(cicada::message::decode::<FlowMsg>("Reply", &json!({"request": "m1"})).is_err(), "a missing value");
    assert_eq!(FlowRun::<SignUpFlow>::named("u1").address().unwrap().as_str(), "test.sign-up/u1");
    let state: FlowState<SignUp> = serde_json::from_value(json!({"input": {"user": "u1"}, "journal": [
        {"kind": "step", "id": "account", "result": "a1"},
        {"kind": "step", "id": "notify", "result": null},
        {"kind": "sleep", "id": "wait", "until": "2026-11-14T00:00:00Z"},
    ]}))
    .unwrap();
    assert_eq!(state.result::<String>("account").unwrap().unwrap(), "a1");
    state.result::<()>("notify").unwrap().unwrap();
    assert_eq!(state.result::<Option<String>>("notify").unwrap().unwrap(), None);
    assert!(state.result::<u64>("account").unwrap().is_err(), "a bad type is an error");
    assert!(state.result::<Value>("wait").is_none(), "a sleep is no step");
    assert!(state.result::<Value>("absent").is_none());
}

/// The states a run writes on its way pass their samples.
#[tokio::test(start_paused = true)]
async fn the_states_a_flow_writes_pass_their_samples() {
    let test = TestActors::builder().with(|node| node.host(FlowActor::new(SignUpFlow))).build().await.unwrap();
    let run = FlowRun::<SignUpFlow>::named("u1");
    test.create(&run, &FlowState::<_>::new(SignUp { user: "u1".into() })).await;
    test.send(&run, FlowMsg::Continue).await;
    for _ in 0..3 {
        test.system().run_due_turns(1).await.unwrap();
        assert_state_sample::<FlowState<SignUp>>(&test.state_json(&run).await.unwrap());
    }
    let at = "2026-01-01T00:00:00Z";
    let account = json!({"kind": "step", "id": "account", "result": "u1@test.sign-up/u1/account", "at": at});
    let sleep = json!({"kind": "sleep", "id": "cool-off", "until": "2026-01-01T00:01:00Z", "at": at});
    assert_eq!(test.state_json(&run).await.unwrap()["journal"], json!([account, sleep]));
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    for _ in 0..2 {
        test.system().run_due_turns(1).await.unwrap();
        assert_state_sample::<FlowState<SignUp>>(&test.state_json(&run).await.unwrap());
    }
    let written = test.state_json(&run).await.unwrap();
    assert_eq!(written["status"], "done");
    assert_eq!(
        written["journal"],
        json!([account, sleep, {"kind": "step", "id": "welcome", "result": 26, "at": "2026-01-01T00:01:00Z"}])
    );
}

/// The result a job replies with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
struct JobResult {
    /// What the job made.
    artifact: String,
}

/// `test.job/<id>`: a target of flow requests, whose message carries the route of its reply.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
struct Job(String);

impl ActorRef for Job {
    const TYPE: &'static str = "test.job";
    type Message = JobMsg;
}

/// The messages of a job.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum JobMsg {
    /// Starts the job; its result goes to `reply`.
    Start {
        /// The size of the job.
        size: u32,
        /// Where the result goes.
        reply: ReplyTo<JobResult>,
    },
}

struct JobActor;

impl Actor for JobActor {
    type Ref = Job;
    type State = NoState;

    async fn handle(&self, turn: &mut Turn<Self>, message: JobMsg) -> HandlerResult {
        let JobMsg::Start { size, reply } = message;
        reply.send(turn, &JobResult { artifact: format!("a{size}") }).await?;
        Ok(())
    }
}

/// Scenario: Stable schema. A target that carries a `ReplyTo` exposes the route in its contract, pinned in
/// `tests/contracts`: two required fields, the address and the message id, the same for every reply type. Adding the
/// route to a target changes its contract like any new field.
#[test]
fn a_reply_route_is_pinned_in_the_contract_of_its_target() {
    let contract = contract_of::<JobActor>().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/contracts");
    let update = std::env::var(UPDATE_CONTRACTS_ENV).is_ok_and(|v| v == "true");
    if let Err(e) = check_references(&fixtures, std::slice::from_ref(&contract), update) {
        panic!("{e}");
    }
    let json = contract.to_json();
    let start = &json["messages"]["Start"];
    assert_eq!(start["required"], json!(["size", "reply"]));
    assert_eq!(start["properties"]["reply"]["$ref"], "#/$defs/ReplyTo");
    let route = &start["$defs"]["ReplyTo"];
    assert_eq!(route["type"], "object");
    assert_eq!(route["required"], json!(["run", "request"]));
    let flow = contract_of::<FlowActor<SignUpFlow>>().unwrap().to_json();
    let entries = flow["state"]["$defs"]["JournalEntry"]["oneOf"].as_array().unwrap().clone();
    let send = entries.iter().find(|e| e["properties"]["kind"]["const"] == "send").unwrap();
    let without = |schema: &Value| {
        let mut schema = schema.clone();
        schema.as_object_mut().unwrap().remove("description");
        schema
    };
    let (run, request) = (&route["properties"]["run"], &route["properties"]["request"]);
    assert_eq!(without(run), without(&send["properties"]["to"]), "the run is an actor address");
    assert_eq!(without(request), without(&send["properties"]["message"]), "the request is a message id");

    let schema = |s: schemars::Schema| serde_json::to_value(s).unwrap();
    assert_eq!(schema(schemars::schema_for!(ReplyTo<String>)), schema(schemars::schema_for!(ReplyTo<u64>)));
    let text: ReplyTo<String> = serde_json::from_value(json!({"run": "test.sign-up/u1", "request": "m1"})).unwrap();
    let number: ReplyTo<u64> = serde_json::from_value(json_of(&text)).unwrap();
    assert_eq!(json_of(&text), json_of(&number), "one wire form for every reply type");
    assert_message_sample::<JobMsg>(&json!({"type": "Start", "size": 3, "reply": {"run": "f/k", "request": "m1"}}));
    assert!(cicada::message::decode::<JobMsg>("Start", &json!({"size": 3, "reply": {"run": "f/k"}})).is_err());
}

/// Scenario: Owned encoded value, through a node: the reply a target sends is a `FlowMsg::Reply` the run's family takes.
#[tokio::test(start_paused = true)]
async fn the_reply_a_target_sends_is_a_flow_message() {
    let test =
        TestActors::builder().with(|node| node.host(JobActor).host(FlowActor::new(SignUpFlow))).build().await.unwrap();
    let run = FlowRun::<SignUpFlow>::named("u1");
    test.create(&run, &FlowState::<_>::new(SignUp { user: "u1".into() })).await;
    test.create(&Job("j1".into()), &NoState {}).await;
    let reply: ReplyTo<JobResult> = serde_json::from_value(json!({"run": "test.sign-up/u1", "request": "m1"})).unwrap();
    test.send(&Job("j1".into()), JobMsg::Start { size: 3, reply }).await;
    test.system().run_due_turns(1).await.unwrap();
    let sent = test.pending(&run).await;
    assert_eq!(sent[0].message_type, "Reply");
    assert_eq!(sent[0].payload, json!({"request": "m1", "value": {"artifact": "a3"}}));
    assert_message_sample::<FlowMsg>(&json!({"type": "Reply", "request": "m1", "value": sent[0].payload["value"]}));
}

/// The snapshot of the row of `cicada.flow-runs`: its name, its version and its JSON Schema, pretty and with sorted keys.
fn row_snapshot_text(version: u32, schema: &Value) -> String {
    let snapshot = json!({"name": FlowRuns::NAME, "version": version, "row": schema});
    serde_json::to_string_pretty(&sorted(&snapshot)).unwrap() + "\n"
}

/// `value` without its descriptions, the doc comments of a schema.
fn without_descriptions(value: &Value) -> Value {
    match value {
        Value::Object(o) => Value::Object(
            o.iter()
                .filter(|(k, _)| k.as_str() != "description")
                .map(|(k, v)| (k.clone(), without_descriptions(v)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(without_descriptions).collect()),
        other => other.clone(),
    }
}

/// Compares the row's snapshot in `file` with `schema` at `version`. With `update`, a snapshot that differs, or is
/// missing, is written instead, except a row that changed more than its descriptions at the recorded version: that
/// fails also with `update`, as a changed row needs a raise of `FlowRuns::VERSION`, and leaves the file as it was.
fn check_row_snapshot(file: &Path, version: u32, schema: &Value, update: bool) -> Result<(), String> {
    let current = row_snapshot_text(version, schema);
    let recorded = std::fs::read_to_string(file).ok();
    if recorded.as_deref() == Some(current.as_str()) {
        return Ok(());
    }
    let old = recorded.as_deref().and_then(|text| serde_json::from_str::<Value>(text).ok());
    if let Some(old) = old.filter(|old| old["version"] == json!(version))
        && without_descriptions(&old["row"]) != without_descriptions(schema)
    {
        return Err(format!(
            "The row of {} changed at version {version} ({}): raise FlowRuns::VERSION, then rewrite the snapshot with \
             {UPDATE_CONTRACTS_ENV}=true",
            FlowRuns::NAME,
            file.display()
        ));
    }
    if update {
        return std::fs::write(file, &current).map_err(|e| format!("Cannot write {}: {e}", file.display()));
    }
    Err(format!(
        "The row of {} differs from its snapshot ({}). If the change is meant, rewrite it with {UPDATE_CONTRACTS_ENV}=true \
         and commit it.",
        FlowRuns::NAME,
        file.display()
    ))
}

/// The row of `FlowRuns` is pinned with its version in `tests/contracts`, so a change of the row without a raise of
/// `VERSION` fails a test.
#[test]
fn the_row_of_the_flow_runs_matches_its_snapshot_at_its_version() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/contracts/cicada.flow-runs.json");
    let update = std::env::var(UPDATE_CONTRACTS_ENV).is_ok_and(|v| v == "true");
    let schema = cicada::schema::root_schema::<FlowRunRow>();
    if let Err(e) = check_row_snapshot(&file, FlowRuns::VERSION, &schema, update) {
        panic!("{e}");
    }
    let text = schema.to_string();
    for word in ["type", "status", "failure", "startedAt", "endedAt", "waiting", "parent", "labels", "cancelling"] {
        assert!(text.contains(&format!("\"{word}\"")), "{word} in {text}");
    }
}

#[test]
fn a_changed_row_needs_a_new_version_and_a_reworded_one_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cicada.flow-runs.json");
    let schema = cicada::schema::root_schema::<FlowRunRow>();
    check_row_snapshot(&file, 1, &schema, true).unwrap();
    check_row_snapshot(&file, 1, &schema, false).unwrap();

    let mut changed = schema.clone();
    changed["properties"]["waiting"] = json!({"type": "integer"});
    let error = check_row_snapshot(&file, 1, &changed, true).unwrap_err();
    assert!(error.contains("raise FlowRuns::VERSION"), "{error}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), row_snapshot_text(1, &schema), "left as it was");
    let error = check_row_snapshot(&file, 2, &changed, false).unwrap_err();
    assert!(error.contains("CICADA_UPDATE_CONTRACTS=true"), "{error}");
    check_row_snapshot(&file, 2, &changed, true).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), row_snapshot_text(2, &changed));

    let mut reworded = changed.clone();
    reworded["properties"]["waiting"]["description"] = json!("Another text.");
    assert!(check_row_snapshot(&file, 2, &reworded, false).is_err());
    check_row_snapshot(&file, 2, &reworded, true).unwrap();
}
