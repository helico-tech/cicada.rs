//! The steps of a flow run over HTTP, `include` of `GET /flows/{type}/{key}` (ADR 0133): every kind of step, of a run
//! of the engine in Rust and of one that the engine in TypeScript stored.
#![cfg(feature = "http")]

use std::collections::BTreeMap;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::runtime::{CreateActorResult, RegisterContractResult};
use cicada::{CreateOptions, TypeName};
use cicada_actors::{Cleanup, Flow, FlowActor, FlowHandle, FlowOutcome, FlowRun, FlowState, Step, Target, flow_routes};
use cicada_test::{Probe, TestActors};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower::ServiceExt;

const SECOND: Duration = Duration::from_secs(1);

/// An actor that keeps what it gets and answers nothing.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Desk {
    name: String,
}

impl ActorRef for Desk {
    const TYPE: &'static str = "desk";
    type Message = Note;
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum Note {
    Note { text: String },
}

/// Fails with its input, or returns 7 without one.
struct Check;

impl Flow for Check {
    const TYPE: &'static str = "test.check";
    type Input = Option<String>;
    type Output = u32;

    async fn run(&self, _step: &mut Step, why: Option<String>) -> Result<u32, HandlerError> {
        why.map_or(Ok(7), |why| Err(HandlerError::permanent(why)))
    }
}

/// Takes every kind of step and stays in the wait for the signal `never`; its cleanup takes one step.
struct Tour;

impl Flow for Tour {
    const TYPE: &'static str = "test.tour";
    type Input = Value;
    type Output = ();

    async fn run(&self, step: &mut Step, _: Value) -> HandlerResult {
        step.run("make", |_key| async { Ok::<_, HandlerError>(json!({"made": 1})) }).await?;
        let refused = step.run("break", |_key| async { Err::<(), _>(HandlerError::permanent("no glue")) }).await;
        assert!(refused.is_err());
        step.sleep("nap", 10 * SECOND).await?;
        let desk = Desk { name: "d1".into() };
        let note = Note::Note { text: "hello".into() };
        step.send("tell", &desk, note.clone()).await?;
        let good = FlowRun::<Check>::named("good");
        let good = step.request_flow::<Check>("ask", Target::child(&good, &FlowState::new(None))).await?;
        let bad = FlowRun::<Check>::named("bad");
        let bad =
            step.request_flow::<Check>("ask-badly", Target::child(&bad, &FlowState::new(Some("no".into())))).await?;
        let _: Vec<FlowOutcome<u32>> = step.wait_all("answers", &[good, bad]).await?;
        let silent = step.request::<_, _, Value, _>("ask-nobody", &desk, |_reply| note).await?;
        let _ = step.wait_timeout("patience", &silent, 60 * SECOND).await?;
        step.signal::<Value>("go").await?;
        let _ = step.signal_timeout::<Value>("late", 5 * SECOND).await?;
        step.signal::<u32>("never").await?;
        Ok(())
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, _: Value) -> HandlerResult {
        cleanup.run("undo", |_key| async { Ok::<_, HandlerError>("undone".to_owned()) }).await?;
        Ok(())
    }
}

async fn node() -> (TestActors, Router) {
    let test = TestActors::builder()
        .with(|node| node.host(FlowActor::new(Tour)).host(FlowActor::new(Check)).host(Probe::<Desk>::new()))
        .build()
        .await
        .unwrap();
    let routes = flow_routes(test.system().clone()).into();
    (test, routes)
}

async fn get(routes: &Router, path: &str) -> (StatusCode, Value) {
    let request = Request::builder().uri(path).body(Body::empty()).unwrap();
    let response = routes.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// Each step as `phase kind id status`.
fn shown(run: &Value) -> Vec<String> {
    let steps = run["steps"].as_array().unwrap_or_else(|| panic!("steps: {run}"));
    let text = |step: &Value, name: &str| step[name].as_str().unwrap().to_owned();
    steps.iter().map(|step| ["phase", "kind", "id", "status"].map(|name| text(step, name)).join(" ")).collect()
}

fn step<'a>(run: &'a Value, id: &str) -> &'a Value {
    run["steps"].as_array().unwrap().iter().find(|step| step["id"] == id).unwrap_or_else(|| panic!("{id}: {run}"))
}

const STEPS: [&str; 13] = [
    "main step make done",
    "main step break failed",
    "main sleep nap done",
    "main send tell done",
    "main request ask done",
    "main request ask-badly failed",
    "main wait answers done",
    "main request ask-nobody open",
    "main wait patience timedOut",
    "main signal go done",
    "main signal late timedOut",
    "main signal never open",
    "cleanup step undo done",
];

#[tokio::test(start_paused = true)]
async fn a_run_shows_its_steps_of_every_kind_and_those_of_its_cleanup() {
    let (test, routes) = node().await;
    test.create(&Desk { name: "d1".into() }, &json!({})).await;
    let run: FlowHandle<'_, Tour> = FlowRun::named("t1").start(test.system(), json!({"for": "ada"})).await.unwrap();
    test.run_until_idle().await;
    let path = "/flows/test.tour/t1";
    let (_, asleep) = get(&routes, &format!("{path}?include=steps")).await;
    assert_eq!(shown(&asleep), ["main step make done", "main step break failed", "main sleep nap open"]);
    assert_eq!(step(&asleep, "nap")["until"], asleep["nextTurnAt"]);

    test.advance_time_by(70 * SECOND).await;
    run.signal("go", &json!({"by": "bo"})).await.unwrap();
    test.run_until_idle().await;
    test.advance_time_by(5 * SECOND).await;
    run.signal("never", "no number").await.unwrap();
    test.run_until_idle().await;
    let (_, waits) = get(&routes, &format!("{path}?include=steps")).await;
    assert_eq!(shown(&waits), STEPS[..12]);
    run.cancel().await.unwrap();
    test.run_until_idle().await;

    let (_, plain) = get(&routes, path).await;
    assert_eq!((plain.get("steps"), plain.get("input"), &plain["status"]), (None, None, &json!("cancelled")));
    let (_, steps) = get(&routes, &format!("{path}?include=steps&include=input")).await;
    assert_eq!((shown(&steps), &steps["input"]), (STEPS.map(str::to_owned).to_vec(), &json!({"for": "ada"})));
    assert!(steps["steps"].as_array().unwrap().iter().all(|step| step.get("result").is_none()), "{steps}");
    assert_eq!(step(&steps, "break")["error"], "no glue");
    assert_eq!(step(&steps, "ask-badly")["error"], "no");
    assert_eq!(step(&steps, "ask-badly")["to"], "test.check/bad");
    assert_eq!(step(&steps, "answers")["waitsFor"], json!(["ask", "ask-badly"]));
    assert_eq!(step(&steps, "patience")["waitsFor"], json!(["ask-nobody"]));
    assert!(step(&steps, "never")["error"].as_str().unwrap().contains("invalid type"), "{steps}");
    let told = step(&steps, "tell");
    let id = MessageId::new(told["message"].as_str().unwrap()).unwrap();
    assert!(test.system().status(&id).await.unwrap().is_some(), "GET /messages/{{id}} has it");
    assert!(steps["steps"].as_array().unwrap().iter().all(|step| step["at"].is_string()), "{steps}");

    // `results` alone gives the steps too.
    let (_, results) = get(&routes, &format!("{path}?include=results")).await;
    let result = |id: &str| step(&results, id).get("result").cloned();
    assert_eq!(result("make"), Some(json!({"made": 1})));
    assert_eq!(result("ask").unwrap()["output"], 7);
    assert_eq!(result("ask-badly").unwrap()["reason"], "no");
    assert_eq!((result("go"), result("undo")), (Some(json!({"by": "bo"})), Some(json!("undone"))));
    for id in ["break", "nap", "tell", "answers", "ask-nobody", "patience", "late", "never"] {
        assert_eq!(result(id), None, "{id}");
    }
    let (status, problem) = get(&routes, &format!("{path}?include=journal")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(problem["detail"], "include must be one of input, steps, results: 'journal'");
}

/// The state that `typescript/test/flow.test.ts` writes with the engine in TypeScript; this node knows only the
/// contract.
#[tokio::test(start_paused = true)]
async fn a_run_of_the_engine_in_typescript_shows_its_steps() {
    let (test, routes) = node().await;
    let messages = BTreeMap::from([("Continue".to_owned(), json!({"type": "object"}))]);
    let journal = json!({"type": "array", "items": {"$ref": "#/$defs/JournalEntry"}});
    let state = json!({
        "type": "object",
        "properties": {"input": {"type": "object"}, "journal": journal},
        "$defs": {"JournalEntry": {"type": "object"}},
    });
    let contract = Contract::new(TypeName::parse("flows.onboarding").unwrap(), state, messages);
    let registered = test.system().register_contract(&contract).await.unwrap();
    assert!(matches!(registered, RegisterContractResult::Registered(_)), "{registered:?}");
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/states/cancelled-by-typescript.json");
    let state: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let address = ActorAddress::parse("flows.onboarding/bob").unwrap();
    let created = test.system().create_actor_with(&address, state, CreateOptions::new()).await.unwrap();
    assert!(matches!(created, CreateActorResult::Created), "{created:?}");

    let (status, run) = get(&routes, "/flows/flows.onboarding/bob?include=results&include=input").await;
    assert_eq!((status, &run["input"]), (StatusCode::OK, &json!({"email": "bob@example.test"})), "{run}");
    let expected = [
        "main step create-account done",
        "main step find-coupon failed",
        "main sleep cool-off done",
        "main send notify done",
        "main request check failed",
        "main wait checked done",
        "main request review open",
        "main wait reviewed timedOut",
        "main signal approval done",
        "main signal plan open",
        "cleanup step delete-account done",
    ];
    assert_eq!(shown(&run), expected);
    assert_eq!(step(&run, "find-coupon")["error"], "no such coupon");
    assert_eq!(step(&run, "check")["error"], "no such address");
    assert_eq!(step(&run, "reviewed")["waitsFor"], json!(["review"]));
    assert_eq!(step(&run, "approval")["result"], json!({"ok": true}));
    assert_eq!(step(&run, "delete-account")["result"], "deleted");
}
