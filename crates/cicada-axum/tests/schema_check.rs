//! The schema check at the HTTP door (http-schema-check, ADR 0026): a node that hosts the types and one that does not,
//! on one store, on virtual time.

mod common;

use std::borrow::Cow;
use std::time::Duration;

use axum::Router;
use cicada::api::problem_types as pt;
use cicada::prelude::*;
use cicada::retention::Retention;
use cicada::time::Timestamp;
use cicada_axum::actor_api;
use common::*;
use schemars::{Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// type `form`: messages that deny unknown fields, carry an instant, a text with a pattern, a shade whose schema is
/// looser than its decoder, a list that refers to itself, other messages of the family or a type whose name a reference
/// escapes, and a state whose schema the validator cannot use.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Form {
    id: String,
}

impl ActorRef for Form {
    const TYPE: &'static str = "form";
    type Message = FormMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", deny_unknown_fields)]
enum FormMsg {
    Strict {
        n: i32,
    },
    At {
        at: Timestamp,
    },
    Code {
        #[schemars(pattern(r"^[a-z]{1,8}$"))]
        code: String,
    },
    Paint {
        shade: Shade,
    },
    Nest {
        node: Node,
    },
    Ship {
        qty: i32,
        note: String,
        to: Option<Place>,
    },
    Batch {
        items: Vec<FormMsg>,
    },
    Line {
        line: Line,
    },
}

/// A type renamed to a name with a space and `<>`, which a reference to its definition escapes.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "Line <v2>")]
struct Line {
    sku: String,
}

/// An optional object of `Ship`.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct Place {
    street: String,
}

/// A list that refers to itself through an `Option`.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct Node {
    items: Vec<i32>,
    next: Option<Box<Node>>,
}

/// A unit enum whose schema allows any text, so that only its decoder refuses another name, and quotes it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Shade {
    Red,
}

impl JsonSchema for Shade {
    fn schema_name() -> Cow<'static, str> {
        "Shade".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "string"})
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct FormState {
    #[serde(default)]
    code: String,
}

/// A schema with a pattern that the validator's regular expressions do not know (an unclosed class).
impl JsonSchema for FormState {
    fn schema_name() -> Cow<'static, str> {
        "FormState".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "object", "properties": {"code": {"type": "string", "pattern": "["}}})
    }
}

struct FormActor;

impl Actor for FormActor {
    type Ref = Form;
    type State = FormState;

    async fn handle(&self, _turn: &mut Turn<Self>, _message: FormMsg) -> HandlerResult {
        Ok(())
    }
}

/// The routers of a node that hosts `counter`, `form`, `maintenance.cleanup` and `watcher` and of one that does not, on
/// one store, with `counter/a`.
struct Nodes {
    host: Router,
    other: Router,
    other_system: ActorSystem,
}

async fn nodes() -> Nodes {
    let store = memory_store();
    let host = node_with(store.clone(), |b| b.host(CounterActor).host(FormActor).host(CleanupActor).host(WatcherActor));
    let host = actor_api(host.await);
    let other_system = node_with(store, |b| b).await;
    let other = actor_api(other_system.clone());
    assert_eq!(put(&host, "/actors/counter/a", r#"{"state": {}}"#).await.status, 201);
    Nodes { host, other, other_system }
}

const SEND: &str = "/actors/counter/a/messages";

fn detail(reply: &Reply) -> String {
    reply.json()["detail"].as_str().expect("a detail").to_owned()
}

/// The sentence of a refusal by the schema, which names no place.
fn refused_payload(message_type: &str, type_name: &str) -> String {
    format!("Payload of '{message_type}' does not match the registered schema; GET /types/{type_name} has it")
}

fn refused_state(type_name: &str) -> String {
    format!("State does not match the registered schema; GET /types/{type_name} has it")
}

/// Waits until the message `id` has the status `status`, as `GET /messages/{id}` tells.
async fn wait_for(app: &Router, id: &str, status: &str) {
    eventually(async || get_json(app, &format!("/messages/{id}")).await["status"] == status).await;
}

/// Scenarios: A node that does not host the type; A node that hosts the type. The same answer and detail on both, which
/// names no place: after a refusal by the schema the hosting node runs no decoder.
#[tokio::test(start_paused = true)]
async fn a_payload_that_does_not_match_is_refused_by_every_node_with_the_same_detail_and_not_stored() {
    let n = nodes().await;
    let other = post(&n.other, SEND, r#"{"id": "m-other", "type": "Add", "payload": {"n": "x"}}"#).await;
    assert_problem(&other, 422, pt::INVALID_PAYLOAD);
    assert_eq!(detail(&other), refused_payload("Add", "counter"));
    assert_problem(&get(&n.other, "/messages/m-other").await, 404, pt::NO_SUCH_MESSAGE);

    let host = post(&n.host, SEND, r#"{"id": "m-host", "type": "Add", "payload": {"n": "x"}}"#).await;
    assert_problem(&host, 422, pt::INVALID_PAYLOAD);
    assert_eq!(detail(&host), detail(&other));
    assert_problem(&get(&n.host, "/messages/m-host").await, 404, pt::NO_SUCH_MESSAGE);
}

/// Scenario: Two places that do not match. The detail names the message type and the schema and no field, on both
/// nodes.
#[tokio::test(start_paused = true)]
async fn a_payload_with_two_wrong_fields_is_refused_with_a_detail_that_names_no_field() {
    let n = nodes().await;
    put(&n.host, "/actors/form/f", r#"{"state": {}}"#).await;
    let body = r#"{"type": "Ship", "payload": {"qty": "x", "note": 5}}"#;
    for app in [&n.other, &n.host] {
        let reply = post(app, "/actors/form/f/messages", body).await;
        assert_problem(&reply, 422, pt::INVALID_PAYLOAD);
        assert_eq!(detail(&reply), refused_payload("Ship", "form"));
    }
}

/// Scenario: A field inside an optional part. The detail names no place, on both nodes.
#[tokio::test(start_paused = true)]
async fn a_wrong_field_inside_an_optional_part_is_refused_with_a_detail_that_names_no_place() {
    let n = nodes().await;
    put(&n.host, "/actors/form/f", r#"{"state": {}}"#).await;
    let body = r#"{"type": "Ship", "payload": {"qty": 1, "note": "n", "to": {"street": 7}}}"#;
    for app in [&n.other, &n.host] {
        let reply = post(app, "/actors/form/f/messages", body).await;
        assert_problem(&reply, 422, pt::INVALID_PAYLOAD);
        assert_eq!(detail(&reply), refused_payload("Ship", "form"));
    }
    let matching = r#"{"type": "Ship", "payload": {"qty": 1, "note": "n", "to": {"street": "s"}}}"#;
    assert_eq!(post(&n.other, "/actors/form/f/messages", matching).await.status, 202);
}

/// Scenario: A payload that matches.
#[tokio::test(start_paused = true)]
async fn a_payload_that_matches_is_accepted_by_a_node_that_does_not_host_the_type() {
    let n = nodes().await;
    let id = send_id(&n.other, SEND, r#"{"type": "Add", "payload": {"n": 1}}"#).await;
    wait_for(&n.other, &id, "done").await;
}

/// Scenario: A field that the type does not know.
#[tokio::test(start_paused = true)]
async fn a_field_that_the_type_does_not_know_is_refused() {
    let n = nodes().await;
    put(&n.host, "/actors/form/f", r#"{"state": {}}"#).await;
    let body = r#"{"type": "Strict", "payload": {"n": 1, "extra": true}}"#;
    let other = post(&n.other, "/actors/form/f/messages", body).await;
    assert_problem(&other, 422, pt::INVALID_PAYLOAD);
    assert_eq!(detail(&other), refused_payload("Strict", "form"));
    let host = post(&n.host, "/actors/form/f/messages", body).await;
    assert_problem(&host, 422, pt::INVALID_PAYLOAD);
    assert_eq!(detail(&host), detail(&other));
}

/// Scenario: A required field is missing: refused by both nodes with the same detail.
#[tokio::test(start_paused = true)]
async fn a_missing_required_field_is_refused_by_every_node() {
    let n = nodes().await;
    let other = post(&n.other, SEND, r#"{"type": "Add", "payload": {}}"#).await;
    assert_problem(&other, 422, pt::INVALID_PAYLOAD);
    assert_eq!(detail(&other), refused_payload("Add", "counter"));
    let host = post(&n.host, SEND, r#"{"type": "Add", "payload": {}}"#).await;
    assert_problem(&host, 422, pt::INVALID_PAYLOAD);
    assert_eq!(detail(&host), detail(&other));
}

/// Scenario: A message type the contract does not have.
#[tokio::test(start_paused = true)]
async fn a_message_type_the_contract_does_not_have_is_an_unknown_message_type_as_before() {
    let n = nodes().await;
    let reply = post(&n.other, SEND, r#"{"type": "Nope", "payload": {"n": "x"}}"#).await;
    assert_problem(&reply, 422, pt::UNKNOWN_MESSAGE_TYPE);
}

/// Scenarios of a create: A node that does not host the type; A state that matches; The actor exists.
#[tokio::test(start_paused = true)]
async fn a_state_that_does_not_match_is_refused_by_a_node_that_does_not_host_the_type_also_for_an_existing_actor() {
    let n = nodes().await;
    let refused = put(&n.other, "/actors/counter/b", r#"{"state": {"total": "x"}}"#).await;
    assert_problem(&refused, 422, pt::INVALID_STATE);
    assert_eq!(detail(&refused), refused_state("counter"));
    assert_problem(&get(&n.other, "/actors/counter/b").await, 404, pt::NO_SUCH_INSTANCE);

    assert_eq!(put(&n.other, "/actors/counter/b", r#"{"state": {"total": 1}}"#).await.status, 201);

    let existing = put(&n.other, "/actors/counter/a", r#"{"state": {"total": "x"}}"#).await;
    assert_problem(&existing, 422, pt::INVALID_STATE);
    let actor = get_json(&n.other, "/actors/counter/a").await;
    assert_eq!((actor["state"].clone(), actor["version"].clone()), (json!({}), json!(0)));
}

/// Scenario: A repeat of a message that does not match.
#[tokio::test(start_paused = true)]
async fn a_repeat_of_a_pending_message_that_does_not_match_is_answered_as_a_repeat() {
    let n = nodes().await;
    let (to, id) = (ActorAddress::parse("counter/a").unwrap(), MessageId::new("m1").unwrap());
    let options = SendOptions::new().id(id).delay(Duration::from_secs(3600));
    let sent = n.other_system.send_message(&to, "Add", json!({"n": "x"}), options).await.unwrap();
    assert!(matches!(sent, cicada::SendResult::Accepted(_)), "{sent:?}");
    let repeat = post(&n.other, SEND, r#"{"id": "m1", "type": "Add", "payload": {"n": "x"}, "delay": "PT1H"}"#).await;
    assert_eq!(repeat.status, 200, "{}", repeat.text);
}

/// Scenario: A repeat of a message that does not match, whose outcome is still shown: a repeat too, unchecked.
#[tokio::test(start_paused = true)]
async fn a_repeat_of_a_message_whose_outcome_is_still_shown_is_answered_as_a_repeat() {
    let n = nodes().await;
    let (to, id) = (ActorAddress::parse("counter/a").unwrap(), MessageId::new("m3").unwrap());
    let sent = n.other_system.send_message(&to, "Add", json!({"n": "x"}), SendOptions::new().id(id)).await.unwrap();
    assert!(matches!(sent, cicada::SendResult::Accepted(_)), "{sent:?}");
    wait_for(&n.other, "m3", "failed").await; // the hosting node cannot decode it; its outcome stays shown
    let repeat = post(&n.other, SEND, r#"{"id": "m3", "type": "Add", "payload": {"n": "x"}}"#).await;
    assert_eq!(repeat.status, 200, "{}", repeat.text);
}

/// Scenario: A repeat of a message whose outcome is hidden.
#[tokio::test(start_paused = true)]
async fn a_repeat_of_a_message_whose_outcome_retention_hides_is_checked() {
    let n = nodes().await;
    let (to, id) = (ActorAddress::parse("counter/a").unwrap(), MessageId::new("m2").unwrap());
    let options = SendOptions::new().id(id).retention(Retention::REMOVE_ON_FAILED);
    let sent = n.other_system.send_message(&to, "Add", json!({"n": "x"}), options).await.unwrap();
    assert!(matches!(sent, cicada::SendResult::Accepted(_)), "{sent:?}");
    eventually(async || get(&n.other, "/messages/m2").await.status == 404).await;
    let repeat = post(&n.other, SEND, r#"{"id": "m2", "type": "Add", "payload": {"n": "x"}}"#).await;
    assert_problem(&repeat, 422, pt::INVALID_PAYLOAD);
}

/// Scenario: A send without an id.
#[tokio::test(start_paused = true)]
async fn a_send_without_an_id_that_does_not_match_is_refused() {
    let n = nodes().await;
    assert_problem(&post(&n.other, SEND, r#"{"type": "Add", "payload": {"n": "x"}}"#).await, 422, pt::INVALID_PAYLOAD);
}

/// Scenarios: A payload that the schema allows and the type cannot decode; The same payload on a node that does not host
/// the type. The schema of an `i32` has no bounds.
#[tokio::test(start_paused = true)]
async fn a_payload_that_only_the_schema_allows_is_refused_by_the_hosting_node_and_fails_in_its_turn_otherwise() {
    let n = nodes().await;
    let too_large = r#"{"type": "Add", "payload": {"n": 3000000000}}"#;
    let host = post(&n.host, SEND, too_large).await;
    assert_problem(&host, 422, pt::INVALID_PAYLOAD);
    assert!(detail(&host).starts_with("Payload of 'Add' cannot be decoded: "), "{}", detail(&host));

    let id = send_id(&n.other, SEND, too_large).await;
    wait_for(&n.other, &id, "failed").await;
}

/// Scenario: A state that the schema allows and the type cannot decode.
#[tokio::test(start_paused = true)]
async fn a_state_that_only_the_schema_allows_is_refused_by_the_hosting_node() {
    let n = nodes().await;
    let reply = put(&n.host, "/actors/counter/c", r#"{"state": {"total": 3000000000}}"#).await;
    assert_problem(&reply, 422, pt::INVALID_STATE);
    assert!(detail(&reply).contains("cannot be decoded"), "{}", detail(&reply));
    assert_problem(&get(&n.host, "/actors/counter/c").await, 404, pt::NO_SUCH_INSTANCE);
}

/// Scenario: A date that is not a date.
#[tokio::test(start_paused = true)]
async fn a_date_that_is_not_a_date_passes_the_door_and_fails_in_its_turn() {
    let n = nodes().await;
    put(&n.host, "/actors/form/f", r#"{"state": {}}"#).await;
    let id = send_id(&n.other, "/actors/form/f/messages", r#"{"type": "At", "payload": {"at": "tomorrow"}}"#).await;
    wait_for(&n.other, &id, "failed").await;
}

/// Scenario: A state schema that cannot be used.
#[tokio::test(start_paused = true)]
async fn a_state_schema_that_cannot_be_used_is_not_enforced() {
    let n = nodes().await;
    assert_eq!(put(&n.other, "/actors/form/g", r#"{"state": {"code": 5}}"#).await.status, 201);
    let state: Value = get_json(&n.other, "/actors/form/g").await["state"].clone();
    assert_eq!(state, json!({"code": 5}));
}

/// The order of a create (design decision 1): the schema before what only a hosting node checks, so a state that does
/// not match gets the same answer and detail on every node; an address that only a hosting node can judge is judged
/// after it.
#[tokio::test(start_paused = true)]
async fn a_state_that_does_not_match_gets_the_same_answer_on_every_node_also_under_an_address_the_ref_refuses() {
    let n = nodes().await;
    let path = "/actors/maintenance.cleanup/x";
    let host = put(&n.host, path, r#"{"state": {"oops": 1}}"#).await;
    let other = put(&n.other, path, r#"{"state": {"oops": 1}}"#).await;
    assert_problem(&host, 422, pt::INVALID_STATE);
    assert_problem(&other, 422, pt::INVALID_STATE);
    assert_eq!(detail(&other), refused_state("maintenance.cleanup"));
    assert_eq!(detail(&host), detail(&other));
    assert_problem(&put(&n.host, path, r#"{"state": {}}"#).await, 422, pt::INVALID_ADDRESS);
    assert_problem(&get(&n.other, path).await, 404, pt::NO_SUCH_INSTANCE);
}

/// Scenarios: A very long value; A very long value that only the decoder refuses. The schema's sentence quotes nothing
/// of the value; the reason of the decoder, for a value the schema allows, may, and is cut.
#[tokio::test(start_paused = true)]
async fn the_detail_of_a_very_long_value_quotes_none_of_it_or_is_cut_with_a_mark() {
    let n = nodes().await;
    put(&n.host, "/actors/form/f", r#"{"state": {}}"#).await;
    let body = json!({"type": "Code", "payload": {"code": "A".repeat(200_000)}}).to_string();
    for app in [&n.other, &n.host] {
        let reply = post(app, "/actors/form/f/messages", &body).await;
        assert_problem(&reply, 422, pt::INVALID_PAYLOAD);
        assert_eq!(detail(&reply), refused_payload("Code", "form"), "the decoder takes any text");
    }
    let body = json!({"type": "Add", "payload": {"n": "x".repeat(200_000)}}).to_string();
    assert_eq!(detail(&post(&n.other, SEND, &body).await), refused_payload("Add", "counter"));
    assert_eq!(detail(&post(&n.host, SEND, &body).await), refused_payload("Add", "counter"));
    let body = json!({"type": "Paint", "payload": {"shade": "q".repeat(200_000)}}).to_string();
    let reply = post(&n.host, "/actors/form/f/messages", &body).await;
    assert_problem(&reply, 422, pt::INVALID_PAYLOAD);
    let detail = detail(&reply);
    assert_eq!(detail.chars().count(), cicada::runtime::MAX_REFUSAL_DETAIL);
    assert!(detail.starts_with("Payload of 'Paint' cannot be decoded: unknown variant `qqq"), "{detail:.80}");
    assert!(detail.ends_with(" … (cut)"), "{}", &detail[detail.len() - 40..]);
}

/// Scenario: A renamed type (schema-reference-names). The schema of `Line` holds the definition `Line <v2>`, so the
/// door checks a send of it on both nodes, and the sample check can use it.
#[tokio::test(start_paused = true)]
async fn a_field_of_a_type_whose_name_a_reference_escapes_is_checked_at_the_door() {
    let n = nodes().await;
    put(&n.host, "/actors/form/f", r#"{"state": {}}"#).await;
    let wrong = r#"{"type": "Line", "payload": {"line": {"sku": 5}}}"#;
    for app in [&n.other, &n.host] {
        let reply = post(app, "/actors/form/f/messages", wrong).await;
        assert_problem(&reply, 422, pt::INVALID_PAYLOAD);
        assert_eq!(detail(&reply), refused_payload("Line", "form"));
    }
    let right = r#"{"type": "Line", "payload": {"line": {"sku": "a"}}}"#;
    assert_eq!(post(&n.other, "/actors/form/f/messages", right).await.status, 202);
    cicada_axum::assert_message_sample::<FormMsg>(&json!({"type": "Line", "line": {"sku": "a"}}));
}

/// The body of a `Batch` whose items are `items`.
fn batch(items: &str) -> String {
    format!(r#"{{"type": "Batch", "payload": {{"items": {items}}}}}"#)
}

/// Scenario: A batch of messages. Its items are messages of the family, also a `Batch`: the door accepts it on every
/// node, as the type decodes it, and the hosting node handles it.
#[tokio::test(start_paused = true)]
async fn a_batch_that_holds_messages_of_its_own_family_is_accepted_by_every_node() {
    let n = nodes().await;
    put(&n.host, "/actors/form/f", r#"{"state": {}}"#).await;
    let items = r#"[{"type": "Strict", "n": 1}, {"type": "Batch", "items": [{"type": "Code", "code": "ab"}]}]"#;
    for app in [&n.other, &n.host] {
        let id = send_id(app, "/actors/form/f/messages", &batch(items)).await;
        wait_for(app, &id, "done").await;
    }
    let sample = json!({"type": "Batch", "items": serde_json::from_str::<Value>(items).unwrap()});
    cicada_axum::assert_message_sample::<FormMsg>(&sample);
}

/// Scenarios: A nested message that is wrong, on a node that hosts the type; … on a node that does not host the type.
/// The schema lets it through on both; the decoder of the hosting node refuses it, and on the other node it fails in
/// its turn with the cause `message`, which a watcher of the actor is told.
#[tokio::test(start_paused = true)]
async fn a_wrong_nested_message_is_refused_by_the_decoder_of_the_hosting_node_and_fails_in_its_turn_otherwise() {
    let n = nodes().await;
    put(&n.host, "/actors/form/f", r#"{"state": {}}"#).await;
    put(&n.host, "/actors/watcher/w", r#"{"state": {}}"#).await;
    assert_eq!(put(&n.host, "/watches", r#"{"target": "form/f", "watcher": "watcher/w"}"#).await.status, 201);
    let body = batch(r#"[{"type": "Strict", "n": "x"}]"#);
    let host = post(&n.host, "/actors/form/f/messages", &body).await;
    assert_problem(&host, 422, pt::INVALID_PAYLOAD);
    assert!(detail(&host).starts_with("Payload of 'Batch' cannot be decoded: "), "{}", detail(&host));
    let id = send_id(&n.other, "/actors/form/f/messages", &body).await;
    wait_for(&n.other, &id, "failed").await;
    eventually(async || !get_json(&n.other, "/actors/watcher/w").await["state"]["failed"].is_null()).await;
    let failed = &get_json(&n.other, "/actors/watcher/w").await["state"]["failed"];
    assert_eq!((failed[0]["messageId"].as_str(), failed[0]["cause"].as_str()), (Some(id.as_str()), Some("message")));
}

/// The body of a `Nest` whose node has `levels` levels, each with the item `item`: `levels + 3` levels deep (the body,
/// the payload, the objects of the node and the innermost list of items). Built as text, without recursion.
fn nest(levels: usize, item: &str) -> String {
    let mut node = format!(r#"{{"items": [{item}], "next": null}}"#);
    for _ in 1..levels {
        node = format!(r#"{{"items": [{item}], "next": {node}}}"#);
    }
    format!(r#"{{"type": "Nest", "payload": {{"node": {node}}}}}"#)
}

/// Scenario: A value at the depth limit (ADR 0029). The payload has 64 levels, the most the door takes; it is checked
/// on a stack of its own on both nodes, and the hosting node then decodes it and handles it. One level deeper is `400`,
/// before the schema check.
#[tokio::test(start_paused = true)]
async fn a_value_at_the_depth_limit_is_checked_like_any_other_and_one_level_deeper_is_400() {
    let n = nodes().await;
    put(&n.host, "/actors/form/f", r#"{"state": {}}"#).await;
    let path = "/actors/form/f/messages";
    for app in [&n.other, &n.host] {
        let id = send_id(app, path, &nest(62, "1")).await;
        wait_for(app, &id, "done").await; // the view of the message is two levels deeper, which a parser reads
    }
    let host = post(&n.host, path, &nest(62, r#""x""#)).await;
    let other = post(&n.other, path, &nest(62, r#""x""#)).await;
    assert_problem(&host, 422, pt::INVALID_PAYLOAD);
    assert_problem(&other, 422, pt::INVALID_PAYLOAD);
    assert_eq!(detail(&other), refused_payload("Nest", "form"));
    assert_eq!(detail(&host), detail(&other));
    for app in [&n.other, &n.host] {
        for item in ["1", r#""x""#] {
            let deeper = post(app, path, &nest(63, item)).await;
            assert_problem(&deeper, 400, pt::BAD_REQUEST);
            assert_eq!(detail(&deeper), "The payload is nested deeper than 64 levels");
        }
    }
}

/// A value `levels` deep: a chain of arrays around a number, built without recursion.
fn arrays(levels: usize) -> Value {
    (0..levels).fold(json!(1), |inner, _| Value::Array(vec![inner]))
}

/// Scenarios: A send over HTTP; A create over HTTP (value-depth). A payload and a state of 65 levels are `400` on both
/// nodes, before the schema check, with a detail that names the limit, and nothing is stored; at 64 levels both are
/// taken. `extra` is no field of `Add` or of the state of `counter`, which neither the schemas nor the decoders refuse.
#[tokio::test(start_paused = true)]
async fn a_send_and_a_create_over_http_beyond_64_levels_are_400_on_every_node() {
    let n = nodes().await;
    let send = |id: &str, levels: usize| {
        json!({"id": id, "type": "Add", "payload": {"n": 1, "extra": arrays(levels - 1)}}).to_string()
    };
    let create = |levels: usize| json!({"state": {"total": 1, "extra": arrays(levels - 1)}}).to_string();
    for (node, app) in [("other", &n.other), ("host", &n.host)] {
        let sent = post(app, SEND, &send(node, 65)).await;
        assert_problem(&sent, 400, pt::BAD_REQUEST);
        assert_eq!(detail(&sent), "The payload is nested deeper than 64 levels");
        assert_problem(&get(app, &format!("/messages/{node}")).await, 404, pt::NO_SUCH_MESSAGE);
        let path = format!("/actors/counter/{node}");
        let created = put(app, &path, &create(65)).await;
        assert_problem(&created, 400, pt::BAD_REQUEST);
        assert_eq!(detail(&created), "The state is nested deeper than 64 levels");
        assert_problem(&get(app, &path).await, 404, pt::NO_SUCH_INSTANCE);

        assert_eq!(post(app, SEND, &send(node, 64)).await.status, 202, "{node}");
        assert_eq!(put(app, &path, &create(64)).await.status, 201, "{node}");
    }
}

/// Scenario: A repeat beyond the depth limit. A `Failed` about a payload of 64 levels is 65 levels deep and pending; a
/// client that sends a message with its id, its type and its payload gets `400`, as the limits come before the repeated
/// id.
#[tokio::test(start_paused = true)]
async fn a_repeat_of_a_pending_notification_beyond_the_depth_limit_is_400() {
    let n = nodes().await;
    put(&n.host, "/actors/watcher/w", r#"{"state": {}}"#).await;
    assert_eq!(put(&n.host, "/watches", r#"{"target": "counter/a", "watcher": "watcher/w"}"#).await.status, 201);
    assert_eq!(post(&n.host, "/actors/watcher/w/mailbox/pause", "").await.status.as_u16(), 204);
    let body = json!({"type": "Fail", "payload": {"reason": "no", "extra": arrays(63)}}).to_string();
    let failed = send_id(&n.host, SEND, &body).await;
    wait_for(&n.host, &failed, "failed").await;
    let mailbox = get_json(&n.host, "/actors/watcher/w/mailbox").await;
    let [notification] = items(&mailbox).as_slice() else { panic!("one notification: {mailbox}") };
    assert_eq!(notification["payload"]["messageId"], failed.as_str());

    let repeat = json!({"id": notification["id"], "type": "Failed", "payload": notification["payload"]}).to_string();
    for app in [&n.other, &n.host] {
        let reply = post(app, "/actors/watcher/w/messages", &repeat).await;
        assert_problem(&reply, 400, pt::BAD_REQUEST);
        assert_eq!(detail(&reply), "The payload is nested deeper than 64 levels");
    }
}

/// type `bill` in version 1: a name that is a number, and a decoder that takes no field it does not know.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
struct BillV1Ref(Ticket);

impl ActorRef for BillV1Ref {
    const TYPE: &'static str = "bill";
    type Message = BillV1Msg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", deny_unknown_fields)]
enum BillV1Msg {
    Add { n: i32 },
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BillV1State {
    #[serde(default)]
    total: i32,
}

struct BillV1;

impl Actor for BillV1 {
    type Ref = BillV1Ref;
    type State = BillV1State;

    async fn handle(&self, _turn: &mut Turn<Self>, _message: BillV1Msg) -> HandlerResult {
        Ok(())
    }
}

/// type `bill` in version 2: any name, the message `Void` and the state field `due`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct BillV2Ref {
    id: String,
}

impl ActorRef for BillV2Ref {
    const TYPE: &'static str = "bill";
    type Message = BillV2Msg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", deny_unknown_fields)]
enum BillV2Msg {
    Add { n: i32 },
    Void,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BillV2State {
    #[serde(default)]
    total: i32,
    #[serde(default)]
    due: Option<String>,
}

struct BillV2;

impl Actor for BillV2 {
    type Ref = BillV2Ref;
    type State = BillV2State;
    const VERSION: u32 = 2;

    async fn handle(&self, turn: &mut Turn<Self>, message: BillV2Msg) -> HandlerResult {
        match message {
            BillV2Msg::Add { n } => turn.state_mut().total += n,
            BillV2Msg::Void => turn.state_mut().total = 0,
        }
        Ok(())
    }
}

/// ADR 0121: a node whose type a newer version replaced answers a request as a node without the type: what only the new
/// contract takes passes and runs on the new node, and what the registered schema refuses is refused by both alike.
#[tokio::test(start_paused = true)]
async fn a_node_whose_type_was_replaced_answers_by_the_registered_contract_alone() {
    let store = memory_store();
    let old = actor_api(node_with(store.clone(), |b| b.host(BillV1)).await);
    let dated = r#"{"state": {"total": 1, "due": "2026-12-31"}}"#;
    assert_eq!(put(&old, "/actors/bill/1", r#"{"state": {}}"#).await.status, 201);
    assert_problem(&put(&old, "/actors/bill/2", dated).await, 422, pt::INVALID_STATE);
    assert_problem(&put(&old, "/actors/bill/x", r#"{"state": {}}"#).await, 422, pt::INVALID_ADDRESS);

    let new = actor_api(node_with(store, |b| b.host(BillV2)).await);
    assert_eq!(put(&old, "/actors/bill/2", dated).await.status, 201);
    assert_eq!(put(&old, "/actors/bill/x", r#"{"state": {}}"#).await.status, 201);
    let sent = post(&old, "/actors/bill/2/messages", r#"{"id": "v", "type": "Void", "payload": {}}"#).await;
    assert_eq!(sent.status, 202, "{}", sent.text);
    wait_for(&old, "v", "done").await;
    assert_eq!(get_json(&new, "/actors/bill/2").await["state"], json!({"total": 0, "due": "2026-12-31"}));
    let repeat = post(&new, "/actors/bill/2/messages", r#"{"id": "v", "type": "Void", "payload": {}}"#).await;
    assert_eq!(repeat.status, 200, "{}", repeat.text);

    for node in [&old, &new] {
        let wrong = post(node, "/actors/bill/2/messages", r#"{"type": "Add", "payload": {"n": "x"}}"#).await;
        assert_problem(&wrong, 422, pt::INVALID_PAYLOAD);
        assert_eq!(detail(&wrong), refused_payload("Add", "bill"));
        let wrong = put(node, "/actors/bill/3", r#"{"state": {"total": "x"}}"#).await;
        assert_problem(&wrong, 422, pt::INVALID_STATE);
        assert_eq!(detail(&wrong), refused_state("bill"));
    }
}
