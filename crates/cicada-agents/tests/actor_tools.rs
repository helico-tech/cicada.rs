//! The ready-made app tool (`specs/agent-run`, "An actor answers a tool"): `ActorTools` with a test desk actor on
//! virtual time with `TestActors`, the inbox `cicada.tool-inbox` alone, and its contract against its reference in
//! `docs/reference/contracts`. Each test that reads the log logs into a subscriber of its own, as `app_tools.rs` does.

use std::io::{self, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cicada::actor::contract_of;
use cicada::prelude::*;
use cicada::store::OutcomeStatus;
use cicada_actors::ReplyRoute;
use cicada_agents::{
    ActorTools, ToolCall, ToolDef, ToolError, ToolInbox, ToolInboxActor, ToolInboxMsg, ToolInboxState, ToolProvider,
    ToolReply,
};
use cicada_test::{TestActors, UPDATE_CONTRACTS_ENV, describe_changes, version_problem};
use futures::FutureExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The test's target: a desk that answers `Ask` by its input's `mode`, and `Answer` through the last route it got.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Desk(String);

impl ActorRef for Desk {
    const TYPE: &'static str = "test.desk";
    type Message = DeskMsg;
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum DeskMsg {
    /// A tool call: `mode` `result` replies a value, `error` an error, `twice` two values; any other mode none.
    Ask { input: Value, reply: ReplyRoute<ToolReply> },
    /// Replies `reply` through the last route.
    Answer { reply: ToolReply },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
struct DeskState {
    asked: Vec<Value>,
    routes: Vec<ReplyRoute<ToolReply>>,
}

struct DeskActor;

impl Actor for DeskActor {
    type Ref = Desk;
    type State = DeskState;

    async fn handle(&self, turn: &mut Turn<Self>, message: DeskMsg) -> HandlerResult {
        match message {
            DeskMsg::Ask { input, reply } => {
                let mode = input["mode"].as_str().unwrap_or_default().to_owned();
                turn.state_mut().asked.push(input);
                turn.state_mut().routes.push(reply.clone());
                match mode.as_str() {
                    "result" => reply.send(turn, &ToolReply::Result { value: json!({"status": "shipped"}) }).await?,
                    "error" => reply.send(turn, &ToolReply::Error { message: "no such order".into() }).await?,
                    "twice" => {
                        reply.send(turn, &ToolReply::Result { value: json!("first") }).await?;
                        reply.send(turn, &ToolReply::Result { value: json!("second") }).await?
                    }
                    _ => return Ok(()),
                };
            }
            DeskMsg::Answer { reply } => {
                let route = turn.state().routes.last().cloned().expect("a route to answer");
                route.send(turn, &reply).await?;
            }
        }
        Ok(())
    }
}

const LIMIT: Duration = Duration::from_secs(30);

/// A node with the inbox and the desk `desk`, and the tools `lookup` and `refuse`: `lookup` asks the desk with its
/// input, `refuse` refuses every call in its closure.
async fn node() -> (TestActors, Arc<ActorTools>) {
    let test = TestActors::builder().with(|node| node.host(ActorTools::inbox()).host(DeskActor)).build().await.unwrap();
    test.create(&Desk("desk".into()), &DeskState::default()).await;
    let tools = desk_tools(test.system().clone());
    (test, Arc::new(tools))
}

fn desk_tools(system: ActorSystem) -> ActorTools {
    let schema = json!({"type": "object"});
    ActorTools::new(system)
        .tool(ToolDef::new("lookup", "Looks up an order", schema.clone()).unwrap(), LIMIT, |call: &ToolCall, reply| {
            let desk = call.input["desk"].as_str().unwrap_or("desk").to_owned();
            Ok((Desk(desk), DeskMsg::Ask { input: call.input.clone(), reply }))
        })
        .unwrap()
        .tool(ToolDef::new("refuse", "Refuses", schema).unwrap(), LIMIT, |_: &ToolCall, _| {
            Err::<(Desk, DeskMsg), _>(ToolError::new("lookup needs an id"))
        })
        .unwrap()
}

fn call(tool: &str, input: Value) -> ToolCall {
    ToolCall::new(ActorAddress::parse("test.agent-run/r1").unwrap(), tool, input)
}

/// Calls `tool` with `input` in a task of its own, and runs the node's turns until the call answers.
async fn ask(test: &TestActors, tools: &Arc<ActorTools>, tool: &str, input: Value) -> Result<Value, ToolError> {
    let tools = Arc::clone(tools);
    let call = call(tool, input);
    let answer = tokio::spawn(async move { tools.call(call).await });
    loop {
        test.run_until_idle().await;
        if answer.is_finished() {
            return answer.await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn inboxes(test: &TestActors) -> Vec<ActorAddress> {
    test.list("cicada.tool-inbox/").await
}

async fn desk(test: &TestActors) -> DeskState {
    test.state(&Desk("desk".into())).await
}

/// The inbox of the call, the only one.
async fn the_inbox(test: &TestActors) -> ToolInbox {
    let inboxes = inboxes(test).await;
    assert_eq!(inboxes.len(), 1, "{inboxes:?}");
    ToolInbox::named(inboxes[0].key())
}

/// What the subscriber wrote.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Log {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

/// The log of this thread, which the calls run on in a current-thread test.
fn logging() -> (Log, tracing::subscriber::DefaultGuard) {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    (log, tracing::subscriber::set_default(subscriber))
}

/// Scenario: A reply. The desk gets the call's input and a reply route to the call's inbox, and its `result` is the
/// tool's value.
#[tokio::test(start_paused = true)]
async fn a_reply_is_the_tools_value() {
    let (test, tools) = node().await;
    let input = json!({"mode": "result", "id": "o-7"});
    assert_eq!(ask(&test, &tools, "lookup", input.clone()).await, Ok(json!({"status": "shipped"})));
    let desk = desk(&test).await;
    assert_eq!(desk.asked, [input]);
    let inbox = the_inbox(&test).await;
    assert_eq!(desk.routes, [ReplyRoute::actor(inbox.address().unwrap())]);
    assert_eq!(serde_json::to_value(&desk.routes[0]).unwrap(), json!({"actor": inbox.address().unwrap().to_string()}));
    assert_eq!(tools.tools().iter().map(ToolDef::name).collect::<Vec<_>>(), ["lookup", "refuse"]);
}

/// Scenario: An error reply.
#[tokio::test(start_paused = true)]
async fn an_error_reply_is_a_tool_error_with_its_text() {
    let (test, tools) = node().await;
    let answer = ask(&test, &tools, "lookup", json!({"mode": "error"})).await;
    assert_eq!(answer, Err(ToolError::new("no such order")));
}

/// Scenario: No reply. The call ends at its limit; the inbox stops itself ten minutes later.
#[tokio::test(start_paused = true)]
async fn no_reply_ends_at_the_limit_and_the_inbox_stops_ten_minutes_later() {
    let (test, tools) = node().await;
    let started = tokio::time::Instant::now();
    let answer = ask(&test, &tools, "lookup", json!({"mode": "silent"})).await;
    assert_eq!(answer, Err(ToolError::new("no answer came within 30 seconds")));
    let waited = started.elapsed();
    assert!((LIMIT..LIMIT + Duration::from_millis(300)).contains(&waited), "{waited:?}");
    let inbox = the_inbox(&test).await;
    test.advance_time_by(Duration::from_secs(600) - (waited - LIMIT) - Duration::from_secs(1)).await;
    assert!(test.exists(&inbox).await, "the inbox stays until the limit and ten minutes");
    test.advance_time_by(Duration::from_secs(2)).await;
    assert!(inboxes(&test).await.is_empty(), "the inbox stopped itself");
    assert!(test.failures().await.is_empty(), "{:?}", test.failures().await);
}

/// Scenario: A late reply. A second reply is ignored; a reply after the limit lands in the inbox, which the call no
/// longer reads, and the inbox stops itself at its expiry.
#[tokio::test(start_paused = true)]
async fn a_second_and_a_late_reply_land_in_the_inbox_and_change_nothing() {
    let (test, tools) = node().await;
    assert_eq!(ask(&test, &tools, "lookup", json!({"mode": "twice"})).await, Ok(json!("first")));
    let inbox = the_inbox(&test).await;
    let state: ToolInboxState = test.state(&inbox).await;
    assert_eq!(state.reply, Some(ToolReply::Result { value: json!("first") }), "the first reply is kept");
    test.system().delete_actor(&inbox.address().unwrap()).await.unwrap();

    let answer = ask(&test, &tools, "lookup", json!({"mode": "silent"})).await;
    assert_eq!(answer, Err(ToolError::new("no answer came within 30 seconds")));
    let late = test.send(&Desk("desk".into()), DeskMsg::Answer { reply: ToolReply::Result { value: json!(1) } }).await;
    test.run_until_idle().await;
    assert_eq!(test.outcome(&late).await.unwrap().status, OutcomeStatus::Done, "the late reply finds the inbox");
    assert!(test.exists(&the_inbox(&test).await).await);
    test.advance_time_by(Duration::from_secs(600)).await;
    assert!(inboxes(&test).await.is_empty(), "the inbox stopped itself at its expiry");
    assert!(test.failures().await.is_empty(), "{:?}", test.failures().await);
}

/// Scenario: A reply after the expiry. The inbox is gone, so the desk's turn fails, as a send to an absent actor does.
#[tokio::test(start_paused = true)]
async fn a_reply_after_the_expiry_fails_the_targets_turn() {
    let (test, tools) = node().await;
    let answer = ask(&test, &tools, "lookup", json!({"mode": "silent"})).await;
    assert!(answer.is_err());
    test.advance_time_by(Duration::from_secs(601)).await;
    assert!(inboxes(&test).await.is_empty());
    let late = test.send(&Desk("desk".into()), DeskMsg::Answer { reply: ToolReply::Result { value: json!(1) } }).await;
    test.run_until_idle().await;
    let failures = test.failures().await;
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert_eq!(failures[0].message_id, late.id, "{failures:?}");
}

/// A stand-in for the inbox type whose family has no `expire`, so that the delayed send of a call is refused.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct NoExpiryInbox(String);

impl ActorRef for NoExpiryInbox {
    const TYPE: &'static str = "cicada.tool-inbox";
    type Message = NoExpiryMsg;
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "camelCase")]
enum NoExpiryMsg {
    Result { value: Value },
}

struct NoExpiryActor;

impl Actor for NoExpiryActor {
    type Ref = NoExpiryInbox;
    type State = ToolInboxState;

    async fn handle(&self, _: &mut Turn<Self>, _: NoExpiryMsg) -> HandlerResult {
        Ok(())
    }
}

/// Scenario: An inbox without its expiry. The inbox is deleted, the cause logged, and the desk gets nothing.
#[tokio::test(start_paused = true)]
async fn an_inbox_without_its_expiry_is_deleted_and_the_call_fails() {
    let (log, _guard) = logging();
    let test = TestActors::builder().with(|node| node.host(NoExpiryActor).host(DeskActor)).build().await.unwrap();
    test.create(&Desk("desk".into()), &DeskState::default()).await;
    let tools = Arc::new(desk_tools(test.system().clone()));
    let answer = ask(&test, &tools, "lookup", json!({"mode": "result"})).await;
    assert_eq!(answer, Err(ToolError::new("the tool lookup could not start its call; see the node's log")));
    assert!(inboxes(&test).await.is_empty(), "the inbox is deleted");
    assert!(desk(&test).await.asked.is_empty(), "the desk got nothing");
    let log = log.text();
    assert!(log.contains("could not get its expiry") && log.contains("does not accept 'expire' messages"), "{log}");
    assert!(log.contains("Deleted"), "{log}");
}

/// Scenario: A request dropped while its inbox is made. A call polled once and dropped still gives its inbox the
/// expiry, and sends the desk nothing. The memory store answers at once, so this checks the setup task; it need not
/// fail without it.
#[tokio::test(start_paused = true)]
async fn a_call_dropped_after_one_poll_leaves_no_inbox_after_its_expiry() {
    let (test, tools) = node().await;
    let answer = tools.call(call("lookup", json!({"mode": "result"}))).now_or_never();
    assert!(answer.is_none(), "the call waits for its setup");
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    test.run_until_idle().await;
    the_inbox(&test).await;
    assert!(desk(&test).await.asked.is_empty(), "a dropped call sends the desk nothing");
    test.advance_time_by(LIMIT + Duration::from_secs(601)).await;
    assert!(inboxes(&test).await.is_empty(), "the inbox stopped itself at its expiry");
    assert!(test.failures().await.is_empty(), "{:?}", test.failures().await);
}

/// A stand-in for the inbox type that keeps a reply as a state `ActorTools` cannot decode: `{"reply": "garbled"}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct GarbledInbox(String);

impl ActorRef for GarbledInbox {
    const TYPE: &'static str = "cicada.tool-inbox";
    type Message = GarbledMsg;
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "camelCase")]
enum GarbledMsg {
    Result { value: Value },
    Expire,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
struct GarbledState {
    #[serde(default)]
    reply: Option<Value>,
}

struct GarbledActor;

impl Actor for GarbledActor {
    type Ref = GarbledInbox;
    type State = GarbledState;

    async fn handle(&self, turn: &mut Turn<Self>, message: GarbledMsg) -> HandlerResult {
        match message {
            GarbledMsg::Result { .. } => turn.state_mut().reply = Some(json!("garbled")),
            GarbledMsg::Expire => turn.stop(),
        }
        Ok(())
    }
}

/// Scenario: An inbox that cannot be read. A state that does not decode ends the call at its limit with a tool error
/// that says so, and the cause is logged; a silent desk with the same inbox type keeps "no answer came".
#[tokio::test(start_paused = true)]
async fn an_inbox_that_cannot_be_read_says_so_at_the_limit() {
    let (log, _guard) = logging();
    let test = TestActors::builder().with(|node| node.host(GarbledActor).host(DeskActor)).build().await.unwrap();
    test.create(&Desk("desk".into()), &DeskState::default()).await;
    let tools = Arc::new(desk_tools(test.system().clone()));
    let started = tokio::time::Instant::now();
    let answer = ask(&test, &tools, "lookup", json!({"mode": "result"})).await;
    let text = "the tool lookup could not read its call's inbox; see the node's log";
    assert_eq!(answer, Err(ToolError::new(text)));
    assert!(started.elapsed() >= LIMIT, "the call reads on to its limit");
    let log = log.text();
    assert_eq!(log.matches("could not read its inbox").count(), 1, "the first failed read is logged: {log}");

    let silent = ask(&test, &tools, "lookup", json!({"mode": "silent"})).await;
    assert_eq!(silent, Err(ToolError::new("no answer came within 30 seconds")));
}

/// A closure's `ToolError` reaches the agent as it is, and nothing is created or sent.
#[tokio::test(start_paused = true)]
async fn a_closures_error_reaches_the_agent_and_sends_nothing() {
    let (test, tools) = node().await;
    assert_eq!(ask(&test, &tools, "refuse", json!({})).await, Err(ToolError::new("lookup needs an id")));
    assert!(inboxes(&test).await.is_empty());
    assert!(desk(&test).await.asked.is_empty());
    let unknown = ask(&test, &tools, "other", json!({})).await;
    assert_eq!(unknown, Err(ToolError::new("the app has no tool \"other\"")));
}

/// A send to the target that fails is a tool error naming the step; the cause is only in the log.
#[tokio::test(start_paused = true)]
async fn a_failing_target_send_is_a_tool_error_without_its_cause() {
    let (log, _guard) = logging();
    let (test, tools) = node().await;
    let absent = ask(&test, &tools, "lookup", json!({"desk": "absent"})).await;
    let text = "the tool lookup could not send its message to test.desk/absent; see the node's log";
    assert_eq!(absent, Err(ToolError::new(text)));
    assert!(log.text().contains("test.desk/absent does not exist"), "{}", log.text());

    let nul = ask(&test, &tools, "lookup", json!({"id": "a\u{0}b"})).await;
    let text = "the tool lookup could not send its message to test.desk/desk; see the node's log";
    assert_eq!(nul, Err(ToolError::new(text)), "the runtime's text stays in the log");
    assert!(log.text().contains("NUL"), "{}", log.text());
    assert!(desk(&test).await.asked.is_empty());
}

/// `.tool` refuses a limit under 1 second or over 110 seconds, and a name added twice.
#[tokio::test(start_paused = true)]
async fn a_bad_limit_and_a_name_added_twice_are_refused() {
    let (test, _) = node().await;
    let def = |name: &str| ToolDef::new(name, "", json!({"type": "object"})).unwrap();
    let ask_desk =
        |call: &ToolCall, reply| Ok((Desk("desk".into()), DeskMsg::Ask { input: call.input.clone(), reply }));
    let tools = || ActorTools::new(test.system().clone());
    for limit in [Duration::from_millis(999), Duration::from_millis(110_001)] {
        let error = tools().tool(def("a"), limit, ask_desk).unwrap_err();
        assert!(error.contains("1 to 110 seconds"), "{error}");
    }
    let both = tools().tool(def("a"), Duration::from_secs(1), ask_desk).unwrap();
    let both = both.tool(def("b"), Duration::from_secs(110), ask_desk).unwrap();
    let error = both.tool(def("a"), LIMIT, ask_desk).unwrap_err();
    assert_eq!(error, "the tool \"a\" is added twice");
}

/// The inbox alone: it keeps its first reply, a result or an error, ignores later ones, and stops at `expire`.
#[tokio::test(start_paused = true)]
async fn the_inbox_keeps_its_first_reply_and_stops_at_expire() {
    let test = TestActors::builder().with(|node| node.host(ToolInboxActor)).build().await.unwrap();
    let inbox = ToolInbox::named("i1");
    test.create(&inbox, &ToolInboxState::default()).await;
    test.send(&inbox, ToolInboxMsg::Error { message: "no such order".into() }).await;
    test.send(&inbox, ToolInboxMsg::Result { value: json!(1) }).await;
    test.run_until_idle().await;
    let state: ToolInboxState = test.state(&inbox).await;
    assert_eq!(state.reply, Some(ToolReply::Error { message: "no such order".into() }));
    assert_eq!(test.state_json(&inbox).await.unwrap(), json!({"reply": {"type": "error", "message": "no such order"}}));
    test.send(&inbox, ToolInboxMsg::Expire).await;
    test.run_until_idle().await;
    assert!(!test.exists(&inbox).await);
    let expire = serde_json::to_value(ToolInboxMsg::Expire).unwrap();
    assert_eq!(expire, json!({"type": "expire"}));
}

/// `value` with the keys of every object sorted, as the references are written.
fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut keys: Vec<&String> = object.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|key| (key.clone(), sorted(&object[key]))).collect::<Map<_, _>>())
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// The inbox's contract against `docs/reference/contracts/cicada.tool-inbox.json`, as text with its descriptions, as
/// `cicada-actors`' `wire_formats.rs` checks the other ready-made types; rewritten by `CICADA_UPDATE_CONTRACTS=true`
/// unless the contract changed and its version did not.
#[test]
fn the_inbox_contract_matches_its_reference() {
    let contract = contract_of::<ToolInboxActor>().unwrap();
    assert_eq!(contract.type_name().as_str(), "cicada.tool-inbox");
    assert_eq!((contract.version(), contract.base_version()), (1, 0));
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/reference/contracts/cicada.tool-inbox.json");
    let current = serde_json::to_string_pretty(&sorted(&contract.to_json())).unwrap() + "\n";
    let recorded = std::fs::read_to_string(&file).ok();
    if recorded.as_deref() == Some(current.as_str()) {
        return;
    }
    let old = recorded
        .as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|json| cicada::contract::Contract::from_json(&json).ok());
    if let Some(problem) = old.as_ref().and_then(|old| version_problem(old, &contract)) {
        panic!("{problem} ({})", file.display());
    }
    if std::env::var(UPDATE_CONTRACTS_ENV).is_ok_and(|value| value == "true") {
        std::fs::write(&file, current).unwrap();
        return;
    }
    let changes = match old {
        None => vec!["the reference is missing or is not a contract".to_owned()],
        Some(old) if old.hash() == contract.hash() => vec!["a description (doc comment) changed".to_owned()],
        Some(old) => describe_changes(&old, &contract),
    };
    panic!(
        "cicada.tool-inbox differs from {}:\n  - {}\nIf the change is meant, rewrite it with \
         {UPDATE_CONTRACTS_ENV}=true and commit it.",
        file.display(),
        changes.join("\n  - ")
    );
}
