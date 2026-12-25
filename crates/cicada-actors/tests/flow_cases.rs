//! The rules of the flow engine as shared cases (ADR 0047, ADR 0108; `docs/flow-cases.md`): every case of
//! `fixtures/flows.json` through the real engine. A case is one turn. A [`Worker`] hosts a flow that plays the case's
//! program with the real [`Step`], on a source that leases that turn and keeps its report. No variable rewrites the
//! expectations.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cicada::api::leases::TurnReportView;
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::runtime::{
    CompleteTurnResult, LeaseTurnsResult, RegisterContractResult, RenewTurnResult, SourceError, SourceTypes,
    TurnCompletion, TurnLease, TurnReport, TurnSource, Worker,
};
use cicada::store::{Message, NodeId, TurnOutcome};
use cicada::time::{self, Timestamp};
use cicada::{ActorSystem, Store, TypeName};
use cicada_actors::{
    Cleanup, Flow, FlowActor, FlowMsg, FlowOutcome, FlowRun, FlowState, MainReply, ReplyTo, Request, Step, StepOptions,
    Target, Waited,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

const HOUR: Duration = Duration::from_secs(3600);

// ---- the form of the file ----

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct File {
    format: u32,
    about: String,
    run: ActorAddress,
    default_retry: Value,
    rules: Vec<Rule>,
    cases: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    id: String,
    title: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    #[serde(rename = "name")]
    _name: String,
    #[serde(rename = "rule")]
    _rule: String,
    flow: Program,
    #[serde(deserialize_with = "instant")]
    now: Timestamp,
    state: Value,
    message: Incoming,
    #[serde(default)]
    calls: Vec<Call>,
    expect: Expect,
}

/// What the flow does, and its settings.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Program {
    #[serde(default)]
    run: Vec<Op>,
    #[serde(default)]
    on_cancel: Vec<Op>,
    retry: Option<RetryPolicy>,
    #[serde(default, deserialize_with = "duration")]
    keep: Option<Duration>,
}

/// One step of a program, named by its first member.
#[derive(Clone, Deserialize)]
#[serde(untagged, rename_all_fields = "camelCase", deny_unknown_fields)]
enum Op {
    Run {
        run: String,
        retry: Option<RetryPolicy>,
        #[serde(rename = "as")]
        kind: Option<Kind>,
        catch: Option<Vec<Op>>,
    },
    All {
        all: String,
        count: usize,
        retry: Option<RetryPolicy>,
        catch: Option<Vec<Op>>,
    },
    Sleep {
        sleep: String,
        #[serde(rename = "for", deserialize_with = "duration")]
        time: Option<Duration>,
    },
    Send {
        send: String,
        to: ActorAddress,
        message: Note,
        create: Option<Create>,
    },
    Request {
        request: String,
        to: ActorAddress,
        message: Note,
        create: Option<Create>,
        on_cancel: Option<Note>,
        #[serde(rename = "as")]
        kind: Option<Kind>,
    },
    RequestFlow {
        request_flow: String,
        key: String,
        #[serde(default)]
        input: Value,
        #[serde(default = "yes")]
        child: bool,
        on_cancel: Option<Note>,
    },
    Wait {
        wait: String,
        #[serde(rename = "for")]
        requests: Vec<Asked>,
        mode: Option<Mode>,
        #[serde(default, deserialize_with = "duration")]
        timeout: Option<Duration>,
    },
    Signal {
        signal: String,
        #[serde(default, deserialize_with = "duration")]
        timeout: Option<Duration>,
        #[serde(rename = "as")]
        kind: Option<Kind>,
    },
    Fail {
        fail: Value,
        #[serde(default)]
        permanent: bool,
        cause: Option<String>,
    },
    Return {
        #[serde(rename = "return")]
        value: Value,
    },
    MainResult {
        main_result: String,
        #[serde(rename = "as")]
        kind: Option<Kind>,
    },
    MainReply {
        main_reply: String,
    },
    CancelFlow {
        cancel_flow: String,
        #[serde(deserialize_with = "duration")]
        timeout: Option<Duration>,
    },
}

/// The type a step asks for; without one it takes any JSON.
#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Text,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Mode {
    All,
    First,
}

/// A request a wait names: one of its own journal, or one of the main journal in a cleanup.
#[derive(Clone, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Asked {
    Own(String),
    Main { main: String },
}

/// A message a program sends.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    #[serde(rename = "type")]
    name: String,
    #[serde(default)]
    payload: Map<String, Value>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Create {
    state: Value,
    #[serde(default)]
    child: bool,
    #[serde(default)]
    labels: BTreeMap<String, String>,
    pinned_to: Option<NodeId>,
}

/// The message of the turn.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Incoming {
    id: MessageId,
    #[serde(rename = "type")]
    name: String,
    #[serde(default = "empty")]
    payload: Value,
    from: Option<ActorAddress>,
    correlation_id: Option<String>,
    retry: Option<RetryPolicy>,
    #[serde(default = "one")]
    attempt: u32,
    #[serde(default)]
    failures: u32,
}

/// One call that the turn makes: its idempotency key, and how it ends.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    key: String,
    #[serde(default, deserialize_with = "present")]
    returns: Option<Value>,
    fails: Option<CallFailure>,
    #[serde(default, deserialize_with = "duration")]
    takes: Option<Duration>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct CallFailure {
    reason: String,
    #[serde(default)]
    permanent: bool,
}

/// What the turn does: its new state and its effects, or how it fails.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expect {
    state: Option<Value>,
    #[serde(default)]
    stop: bool,
    #[serde(default)]
    sends: Vec<Value>,
    #[serde(default)]
    creates: Vec<Value>,
    #[serde(default)]
    cancels: Vec<Value>,
    fails: Option<TurnFails>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TurnFails {
    reason: Value,
    retryable: bool,
}

fn yes() -> bool {
    true
}

fn one() -> u32 {
    1
}

fn empty() -> Value {
    json!({})
}

/// A member that is there, `null` included.
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

fn duration<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Duration>, D::Error> {
    time::parse_duration(&String::deserialize(d)?).map(Some).map_err(serde::de::Error::custom)
}

fn instant<'de, D: Deserializer<'de>>(d: D) -> Result<Timestamp, D::Error> {
    time::parse_instant(&String::deserialize(d)?).map_err(serde::de::Error::custom)
}

/// Writes out the short forms of a case: `$repeat` in a list, `$chars`, a text of that many `x` between `before` and
/// `then`, `$deep`, a list in a list that many levels deep, around `of` when it is there, and `"retry": "default"`.
fn expand(value: &Value, default_retry: &Value) -> Value {
    let again = |value: &Value| expand(value, default_retry);
    match value {
        Value::Array(items) => {
            let mut out = Vec::new();
            for item in items {
                match (form(item, "$repeat", &["of"]), item.get("of")) {
                    (Some(count), Some(of)) => out.extend((0..count).map(|n| numbered(&again(of), n))),
                    _ => out.push(again(item)),
                }
            }
            Value::Array(out)
        }
        Value::Object(map) => {
            if let Some(count) = form(value, "$chars", &["before", "then"]) {
                let text = |name: &str| value[name].as_str().unwrap_or_default();
                return Value::String(format!("{}{}{}", text("before"), "x".repeat(count as usize), text("then")));
            }
            if let Some(depth) = form(value, "$deep", &["of"]) {
                return match value.get("of") {
                    Some(of) => (0..depth).fold(again(of), |inner, _| json!([inner])),
                    None => (1..depth).fold(json!([]), |inner, _| json!([inner])),
                };
            }
            let entry = |(name, value): (&String, &Value)| match name.as_str() {
                "retry" if value == "default" => (name.clone(), default_retry.clone()),
                _ => (name.clone(), again(value)),
            };
            Value::Object(map.iter().map(entry).collect())
        }
        other => other.clone(),
    }
}

/// The number of the short form `name`, when `value` is one: it has no member but that one and `others`.
fn form(value: &Value, name: &str, others: &[&str]) -> Option<u64> {
    value.as_object()?.keys().all(|key| key == name || others.contains(&key.as_str())).then(|| value[name].as_u64())?
}

/// The first member with a `$` in `value`, or in anything in it, that is not `allowed`.
fn dollar(value: &Value, allowed: &str) -> Option<String> {
    match value {
        Value::Array(items) => items.iter().find_map(|item| dollar(item, allowed)),
        Value::Object(map) => map.iter().find_map(|(name, value)| {
            let unknown = name.starts_with('$') && name != allowed;
            if unknown { Some(name.clone()) } else { dollar(value, allowed) }
        }),
        _ => None,
    }
}

/// `value` with every `{n}` in its texts written as `n`.
fn numbered(value: &Value, n: u64) -> Value {
    texts(value, &|text| Value::String(text.replace("{n}", &n.to_string())))
}

/// `value` with every text in it, the names of members aside, replaced.
fn texts(value: &Value, of: &dyn Fn(&str) -> Value) -> Value {
    match value {
        Value::String(text) => of(text),
        Value::Array(items) => items.iter().map(|item| texts(item, of)).collect(),
        Value::Object(map) => Value::Object(map.iter().map(|(name, v)| (name.clone(), texts(v, of))).collect()),
        other => other.clone(),
    }
}

// ---- the flow that plays a program ----

/// Any actor, by its address.
#[derive(Clone, Serialize, Deserialize)]
struct Anyone(ActorAddress);

impl ActorRef for Anyone {
    const TYPE: &'static str = "cases.any";
    type Message = Raw;

    fn address(&self) -> Result<ActorAddress, cicada::address::AddressError> {
        Ok(self.0.clone())
    }
}

/// Any message: its fields with its type name as `type`.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
struct Raw(Value);

/// The type of the child runs. A case has only their messages.
struct Child;

impl Flow for Child {
    const TYPE: &'static str = "flows.child";
    type Input = Value;
    type Output = Value;

    async fn run(&self, _step: &mut Step, _input: Value) -> Result<Value, HandlerError> {
        Err(HandlerError::permanent("a case runs no child"))
    }
}

/// The calls a case lists, and the keys of those that were made.
struct World {
    script: Vec<Call>,
    made: Vec<String>,
}

thread_local! {
    /// The retry policy of the flow of the case that runs, as [`Flow::retry`] has no `self`. The test's runtime has one
    /// thread.
    static RETRY: RefCell<Option<RetryPolicy>> = const { RefCell::new(None) };
}

struct CaseFlow {
    program: Program,
    world: Arc<Mutex<World>>,
}

impl Flow for CaseFlow {
    const TYPE: &'static str = "flows.case";
    type Input = Value;
    type Output = Value;

    fn retry() -> RetryPolicy {
        RETRY.with_borrow(Clone::clone).unwrap_or_else(Child::retry)
    }

    fn keep(&self) -> Option<Duration> {
        self.program.keep
    }

    async fn run(&self, step: &mut Step, input: Value) -> Result<Value, HandlerError> {
        let mut player = Player::new(&self.world, input);
        Ok(player.play(&mut Stage::Main(step), &self.program.run).await?.unwrap_or_default())
    }

    async fn on_cancel(&self, cleanup: &mut Cleanup, input: Value) -> HandlerResult {
        let mut player = Player::new(&self.world, input);
        player.play(&mut Stage::Cleanup(cleanup), &self.program.on_cancel).await.map(|_| ())
    }
}

/// The journal a program runs over.
enum Stage<'a> {
    Main(&'a mut Step),
    Cleanup(&'a mut Cleanup),
}

impl Stage<'_> {
    fn step(&mut self) -> &mut Step {
        match self {
            Stage::Main(step) => step,
            Stage::Cleanup(cleanup) => cleanup,
        }
    }

    fn cleanup(&mut self) -> &mut Cleanup {
        match self {
            Stage::Main(_) => panic!("only a cleanup looks into the main journal"),
            Stage::Cleanup(cleanup) => cleanup,
        }
    }
}

/// A request of the program, by the type of its reply.
#[derive(Clone)]
enum Ask {
    Any(Request<Value>),
    Text(Request<String>),
    Run(Request<FlowOutcome<Value>>),
}

/// One run of a program: what its steps gave so far.
struct Player<'w> {
    world: &'w Mutex<World>,
    input: Value,
    results: HashMap<String, Value>,
    asked: HashMap<String, Ask>,
    /// The errors that a `catch` took.
    errors: HashMap<String, HandlerError>,
}

type Played<'a> = Pin<Box<dyn Future<Output = Result<Option<Value>, HandlerError>> + Send + 'a>>;

impl<'w> Player<'w> {
    fn new(world: &'w Mutex<World>, input: Value) -> Self {
        Self { world, input, results: HashMap::new(), asked: HashMap::new(), errors: HashMap::new() }
    }

    /// Plays `ops` in order, to the first `return`.
    fn play<'a>(&'a mut self, stage: &'a mut Stage<'_>, ops: &'a [Op]) -> Played<'a> {
        Box::pin(async move {
            for op in ops {
                if let Some(output) = self.op(stage, op).await? {
                    return Ok(Some(output));
                }
            }
            Ok(None)
        })
    }

    async fn op(&mut self, stage: &mut Stage<'_>, op: &Op) -> Result<Option<Value>, HandlerError> {
        match op {
            Op::Run { run: id, retry, kind, catch } => {
                let options = StepOptions { retry: retry.clone() };
                let world = self.world;
                let step = stage.step();
                let result = match kind {
                    None => step.run_with(id, options, |key| call(world, key)).await,
                    Some(Kind::Text) => {
                        let text =
                            |key| async { call(world, key).await.map(|v| v.as_str().expect("a text").to_owned()) };
                        step.run_with(id, options, text).await.map(Value::String)
                    }
                };
                return self.caught(stage, id, result, catch.as_deref()).await;
            }
            Op::All { all: id, count, retry, catch } => {
                let options = StepOptions { retry: retry.clone() };
                let world = self.world;
                let calls = (0..*count).map(|_| move |key| call(world, key)).collect::<Vec<_>>();
                let result = stage.step().all_with(id, options, calls).await.map(Value::Array);
                return self.caught(stage, id, result, catch.as_deref()).await;
            }
            Op::Sleep { sleep: id, time } => stage.step().sleep(id, time.unwrap_or_default()).await?,
            Op::Send { send: id, to, message, create } => {
                let raw = self.message(stage, message);
                let to = Anyone(to.clone());
                match create {
                    None => stage.step().send(id, &to, raw).await?,
                    Some(create) => {
                        let state = self.value(stage, &create.state);
                        stage.step().send(id, created(&to, &state, create), raw).await?;
                    }
                }
            }
            Op::Request { request: id, to, message, create, on_cancel, kind } => {
                let raw = self.message(stage, message);
                let to = Anyone(to.clone());
                let stop = on_cancel.as_ref().map(|stop| self.message(stage, stop));
                let ask = match create {
                    None => ask(stage.step(), id, Target::existing(&to), raw, stop, *kind).await?,
                    Some(create) => {
                        let state = self.value(stage, &create.state);
                        ask(stage.step(), id, created(&to, &state, create), raw, stop, *kind).await?
                    }
                };
                self.asked.insert(id.clone(), ask);
            }
            Op::RequestFlow { request_flow: id, key, input, child, on_cancel } => {
                let run = FlowRun::<Child>::named(key.as_str());
                let initial = FlowRun::<Child>::initial(self.value(stage, input));
                let mut target = if *child { Target::child(&run, &initial) } else { Target::create(&run, &initial) };
                if let Some(stop) = on_cancel {
                    let stop: FlowMsg = serde_json::from_value(self.message(stage, stop).0).expect("a flow's message");
                    target = target.on_cancel(stop);
                }
                self.asked.insert(id.clone(), Ask::Run(stage.step().request_flow(id, target).await?));
            }
            Op::Wait { wait: id, requests, mode, timeout } => {
                let mut asks = Vec::new();
                for request in requests {
                    asks.push(match request {
                        Asked::Own(id) => self.asked.get(id).cloned().unwrap_or_else(|| panic!("no request {id}")),
                        Asked::Main { main } => {
                            let request = stage.cleanup().main_request(main)?;
                            Ask::Any(request.unwrap_or_else(|| panic!("no main request {main}")))
                        }
                    });
                }
                let step = stage.step();
                let of = |ask: &Ask| match ask {
                    Ask::Any(request) => Some(request.clone()),
                    _ => None,
                };
                let texts = |ask: &Ask| match ask {
                    Ask::Text(request) => Some(request.clone()),
                    _ => None,
                };
                let runs = |ask: &Ask| match ask {
                    Ask::Run(request) => Some(request.clone()),
                    _ => None,
                };
                let value = if let Some(asks) = asks.iter().map(of).collect::<Option<Vec<_>>>() {
                    wait(step, id, &asks, *mode, *timeout).await?
                } else if let Some(asks) = asks.iter().map(texts).collect::<Option<Vec<_>>>() {
                    wait(step, id, &asks, *mode, *timeout).await?
                } else if let Some(asks) = asks.iter().map(runs).collect::<Option<Vec<_>>>() {
                    wait(step, id, &asks, *mode, *timeout).await?
                } else {
                    panic!("wait {id} names requests of more than one type");
                };
                self.results.insert(id.clone(), value);
            }
            Op::Signal { signal: name, timeout, kind } => {
                let step = stage.step();
                let value = match kind {
                    None => signal::<Value>(step, name, *timeout).await?,
                    Some(Kind::Text) => signal::<String>(step, name, *timeout).await?,
                };
                self.results.insert(name.clone(), value);
            }
            Op::Fail { fail, permanent, cause } => {
                let text = self.value(stage, fail);
                let text = text.as_str().unwrap_or_else(|| panic!("an error has a text, not {text}")).to_owned();
                return Err(match cause {
                    Some(id) => self.errors.remove(id).unwrap_or_else(|| panic!("`{id}` did not fail")).context(text),
                    None if *permanent => HandlerError::permanent(text),
                    None => HandlerError::msg(text),
                });
            }
            Op::Return { value } => return Ok(Some(self.value(stage, value))),
            Op::MainResult { main_result: id, kind } => {
                let result = match kind {
                    None => stage.cleanup().main_result(id)?,
                    Some(Kind::Text) => stage.cleanup().main_result(id)?.map(Value::String),
                };
                self.results.insert(id.clone(), result.unwrap_or_default());
            }
            Op::MainReply { main_reply: id } => {
                let cleanup = stage.cleanup();
                let value = match cleanup.main_request::<Value>(id)? {
                    None => Value::Null,
                    Some(request) => match cleanup.main_reply(&request)? {
                        MainReply::Open => json!("open"),
                        MainReply::Closed => json!("closed"),
                        MainReply::Replied(value) => json!({"replied": value}),
                    },
                };
                self.results.insert(id.clone(), value);
            }
            Op::CancelFlow { cancel_flow: id, timeout } => {
                let end = stage.cleanup().cancel_flow::<Value>(id, timeout.unwrap_or_default()).await?;
                self.results.insert(id.clone(), end.map(|end| waited(end, plain)).unwrap_or_default());
            }
        }
        Ok(None)
    }

    /// The result of the step `id`, or, with a `catch`, what that does about its error.
    async fn caught(
        &mut self,
        stage: &mut Stage<'_>,
        id: &str,
        result: Result<Value, HandlerError>,
        catch: Option<&[Op]>,
    ) -> Result<Option<Value>, HandlerError> {
        match (result, catch) {
            (Ok(value), _) => {
                self.results.insert(id.to_owned(), value);
                Ok(None)
            }
            (Err(error), None) => Err(error),
            (Err(error), Some(ops)) => {
                self.results.insert(id.to_owned(), Value::String(error.reason()));
                self.errors.insert(id.to_owned(), error);
                self.play(stage, ops).await
            }
        }
    }

    /// `value` with its references written out.
    fn value(&self, stage: &mut Stage<'_>, value: &Value) -> Value {
        match value {
            Value::Array(items) => items.iter().map(|item| self.value(stage, item)).collect(),
            Value::Object(map) => match map.iter().next().filter(|_| map.len() == 1) {
                Some((name, id)) if name == "$" => {
                    let id = id.as_str().expect("the id of a step");
                    self.results.get(id).cloned().unwrap_or_else(|| panic!("no result of `{id}` yet"))
                }
                Some((name, _)) if name == "$input" => self.input.clone(),
                Some((name, _)) if name == "$mayHaveRun" => json!(stage.step().may_have_run()),
                Some((name, _)) if name == "$failure" => json!(stage.cleanup().failure()),
                Some((name, id)) if name == "$mainKey" => {
                    json!(stage.cleanup().main_key(id.as_str().expect("the id of a step")).expect("a step id"))
                }
                Some((name, _)) if name.starts_with('$') => panic!("no reference {name}"),
                _ => Value::Object(map.iter().map(|(name, v)| (name.clone(), self.value(stage, v))).collect()),
            },
            other => other.clone(),
        }
    }

    fn message(&self, stage: &mut Stage<'_>, note: &Note) -> Raw {
        let mut fields = self.value(stage, &Value::Object(note.payload.clone()));
        fields["type"] = json!(note.name);
        Raw(fields)
    }
}

/// The call of a step with `key`: what the case says it gives, when it is the next call that the case lists.
async fn call(world: &Mutex<World>, key: String) -> Result<Value, HandlerError> {
    let next = {
        let mut world = world.lock().unwrap();
        world.made.push(key.clone());
        world.script.get(world.made.len() - 1).filter(|call| call.key == key).cloned()
    };
    let Some(next) = next else {
        return Err(HandlerError::permanent(format!("the case does not list the call {key} here")));
    };
    if let Some(time) = next.takes {
        tokio::time::sleep(time).await;
    }
    match (next.returns, next.fails) {
        (Some(value), None) => Ok(value),
        (None, Some(CallFailure { reason, permanent: true })) => Err(HandlerError::permanent(reason)),
        (None, Some(CallFailure { reason, permanent: false })) => Err(HandlerError::msg(reason)),
        _ => panic!("the call {key} either returns or fails"),
    }
}

fn created<'a>(to: &'a Anyone, state: &'a Value, create: &Create) -> Target<'a, Anyone, Value> {
    let mut target = if create.child { Target::child(to, state) } else { Target::create(to, state) };
    if let Some(node) = &create.pinned_to {
        target = target.pinned_to(node.clone());
    }
    for (name, value) in &create.labels {
        target = target.label(name, value);
    }
    target
}

async fn ask<S: Serialize + Sync + ?Sized>(
    step: &mut Step,
    id: &str,
    mut to: Target<'_, Anyone, S>,
    message: Raw,
    stop: Option<Raw>,
    kind: Option<Kind>,
) -> Result<Ask, HandlerError> {
    if let Some(stop) = stop {
        to = to.on_cancel(stop);
    }
    Ok(match kind {
        None => Ask::Any(step.request(id, to, |reply| with_reply(message, reply)).await?),
        Some(Kind::Text) => Ask::Text(step.request(id, to, |reply| with_reply(message, reply)).await?),
    })
}

/// A request's message, with the reply address as its member `reply`.
fn with_reply<T>(mut message: Raw, reply: ReplyTo<T>) -> Raw {
    message.0["reply"] = json!(reply);
    message
}

/// What a wait gives a program.
async fn wait<T: Serialize + DeserializeOwned + Send + Sync>(
    step: &mut Step,
    id: &str,
    asked: &[Request<T>],
    mode: Option<Mode>,
    timeout: Option<Duration>,
) -> Result<Value, HandlerError> {
    let first = |(index, value): (usize, T)| json!({"index": index, "value": value});
    Ok(match (mode, timeout) {
        (None, None) => plain(step.wait(id, &asked[0]).await?),
        (None, Some(timeout)) => waited(step.wait_timeout(id, &asked[0], timeout).await?, plain),
        (Some(Mode::All), None) => plain(step.wait_all(id, asked).await?),
        (Some(Mode::All), Some(timeout)) => {
            step.wait_all_timeout(id, asked, timeout).await?.into_iter().map(|end| waited(end, plain)).collect()
        }
        (Some(Mode::First), None) => first(step.wait_first(id, asked).await?),
        (Some(Mode::First), Some(timeout)) => waited(step.wait_first_timeout(id, asked, timeout).await?, first),
    })
}

async fn signal<T: Serialize + DeserializeOwned + Send>(
    step: &mut Step,
    name: &str,
    timeout: Option<Duration>,
) -> Result<Value, HandlerError> {
    Ok(match timeout {
        None => plain(step.signal::<T>(name).await?),
        Some(timeout) => waited(step.signal_timeout::<T>(name, timeout).await?, plain),
    })
}

fn plain<T: Serialize>(value: T) -> Value {
    json!(value)
}

fn waited<T>(end: Waited<T>, value: impl FnOnce(T) -> Value) -> Value {
    match end {
        Waited::Received(received) => json!({"received": value(received)}),
        Waited::TimedOut => json!("timedOut"),
    }
}

// ---- the source of one turn ----

/// Leases one turn and keeps its report. The types of a case are registered in a system without actors.
struct OneTurn {
    types: ActorSystem,
    lease: Mutex<Option<TurnLease>>,
    report: Mutex<Option<TurnReport>>,
}

#[async_trait::async_trait]
impl TurnSource for OneTurn {
    async fn register_contract(&self, contract: &Contract) -> Result<RegisterContractResult, SourceError> {
        TurnSource::register_contract(&self.types, contract).await
    }

    async fn list_types(&self) -> Result<SourceTypes, SourceError> {
        TurnSource::list_types(&self.types).await
    }

    async fn lease_turns(
        &self,
        _owner: &NodeId,
        _types: &BTreeMap<TypeName, String>,
        _limit: usize,
    ) -> Result<LeaseTurnsResult, SourceError> {
        Ok(LeaseTurnsResult::Leased(self.lease.lock().unwrap().take().into_iter().collect()))
    }

    async fn renew_turn(&self, _actor: &ActorAddress, _epoch: i64) -> Result<RenewTurnResult, SourceError> {
        Err(SourceError::Fatal("a case is shorter than its lease".to_owned()))
    }

    async fn release_turn(&self, _actor: &ActorAddress, _epoch: i64) -> Result<(), SourceError> {
        Ok(())
    }

    async fn complete_turn(
        &self,
        _actor: &ActorAddress,
        _epoch: i64,
        _message_id: &MessageId,
        report: TurnReport,
    ) -> Result<CompleteTurnResult, SourceError> {
        *self.report.lock().unwrap() = Some(report);
        let (outcome, cause, sent) = (TurnOutcome::Done, None, Vec::new());
        Ok(CompleteTurnResult::Completed(TurnCompletion { outcome, cause, version: 2, sent, cancelled: Vec::new() }))
    }
}

/// The types a case may send to, with the names of their messages.
const TYPES: [(&str, &[&str]); 5] = [
    ("cases.worker", &["Work", "Stop"]),
    ("cases.caller", &["FlowDone", "FlowCancelled", "FlowFailed"]),
    ("flows.case", &["Continue", "Reply", "Cancel", "Start", "Retry", "Signal", "Remove"]),
    ("flows.child", &["Continue", "Reply", "Cancel", "Start", "Retry", "Signal", "Remove"]),
    ("flows.parent", &["Continue", "Reply", "Cancel", "Start", "Retry", "Signal", "Remove"]),
];

// ---- running the cases ----

/// Runs every case of the file and returns how many there are, or all that is wrong.
async fn check(file: Value) -> Result<usize, Vec<String>> {
    let file: File = serde_json::from_value(file).map_err(|e| vec![format!("the file: {e}")])?;
    let mut problems = Vec::new();
    if file.format != 1 || file.about.is_empty() {
        problems.push("the file has format 1 and says what it is about".to_owned());
    }
    let mut rules = BTreeSet::new();
    for rule in &file.rules {
        if !rules.insert(rule.id.as_str()) || rule.title.is_empty() {
            problems.push(format!("the rule {} is listed once, with a title", rule.id));
        }
    }
    let mut names = BTreeSet::new();
    let mut covered = BTreeSet::new();
    for case in &file.cases {
        let name = case["name"].as_str().unwrap_or_default();
        if name.is_empty() || !names.insert(name) {
            problems.push(format!("a case has a name of its own, not {name:?}"));
        }
        let rule = case["rule"].as_str().unwrap_or_default();
        if !rules.contains(rule) {
            problems.push(format!("{name}: there is no rule {rule:?}"));
        }
        covered.insert(rule);
        if let Err(problem) = run(&file, case).await {
            problems.push(format!("{name}: {problem}"));
        }
    }
    problems.extend(rules.difference(&covered).map(|rule| format!("the rule {rule} has no case")));
    if problems.is_empty() { Ok(file.cases.len()) } else { Err(problems) }
}

/// Runs one case: `Err` says what differs.
async fn run(file: &File, case: &Value) -> Result<(), String> {
    let case = expand(case, &file.default_retry);
    // A program checks its references when it plays them.
    for (part, allowed) in [("state", ""), ("message", ""), ("calls", ""), ("expect", "$starts")] {
        if let Some(name) = dollar(&case[part], allowed) {
            return Err(format!("not a case: {part} has no form {name}"));
        }
    }
    let case: Case = serde_json::from_value(case).map_err(|e| format!("not a case: {e}"))?;
    let Case { flow, now, state, message, calls, expect, .. } = case;
    known(&state, &message)?;
    RETRY.set(flow.retry.clone());
    let lease = TurnLease {
        actor: file.run.clone(),
        epoch: 1,
        message: Message {
            id: message.id,
            to: file.run.clone(),
            from: message.from,
            message_type: message.name,
            payload: message.payload,
            deliver_at: now,
            correlation_id: message.correlation_id,
            headers: BTreeMap::new(),
            seq: 1,
            attempt: message.attempt,
            failures: message.failures,
            lost_claims: 0,
            last_error: None,
            retry: message.retry,
            caused_by: None,
            retention: None,
            notification: false,
        },
        state: state.clone(),
        version: 1,
        claimed_at: now,
        lease_until: time::add(now, HOUR).map_err(|e| e.to_string())?,
        ttl: HOUR,
    };
    let types = ActorSystem::builder(Store::memory()).build();
    for (name, messages) in TYPES.iter().filter(|(name, _)| *name != CaseFlow::TYPE) {
        let messages: Map<String, Value> = messages.iter().map(|name| ((*name).to_owned(), json!({}))).collect();
        let contract = Contract::from_json(&json!({"type": name, "state": {}, "messages": messages})).unwrap();
        let registered = types.register_contract(&contract).await.unwrap();
        assert!(matches!(registered, RegisterContractResult::Registered(_)), "{registered:?}");
    }
    let source = Arc::new(OneTurn { types, lease: Mutex::new(Some(lease)), report: Mutex::default() });
    let world = Arc::new(Mutex::new(World { script: calls, made: Vec::new() }));
    let worker =
        Worker::builder(source.clone()).host(FlowActor::new(CaseFlow { program: flow, world: world.clone() })).build();
    let ran = worker.run_due_turns(1).await.map_err(|e| e.to_string())?;
    let report = source.report.lock().unwrap().take().ok_or(format!("{ran} turns ran, and none reported"))?;
    let world = world.lock().unwrap();
    let listed: Vec<&String> = world.script.iter().map(|call| &call.key).collect();
    if world.made.iter().ne(listed.iter().copied()) {
        return Err(format!("the turn made the calls {:?}, and the case lists {listed:?}", world.made));
    }
    let (found, expected) = (found(report, &state), expected(expect, &state)?);
    if !matches(&found, &expected) {
        let text = |value: &Value| serde_json::to_string_pretty(value).unwrap();
        return Err(format!("the turn gave\n{}\nand the case expects\n{}", text(&found), text(&expected)));
    }
    Ok(())
}

/// Refuses a member of the state or the payload that the engine does not know: it would read it as absent.
fn known(state: &Value, message: &Incoming) -> Result<(), String> {
    let read: FlowState<Value, Value> =
        serde_json::from_value(state.clone()).map_err(|e| format!("not a state: {e}"))?;
    if !holds(&json!(read), state) {
        return Err(format!("the engine reads the state as {}", json!(read)));
    }
    let read: FlowMsg = cicada::message::decode(&message.name, &message.payload).map_err(|e| e.to_string())?;
    let read = cicada::message::encode(&read).map_err(|e| e.to_string())?.payload;
    if read != message.payload {
        return Err(format!("the engine reads the payload as {read}"));
    }
    Ok(())
}

/// Whether `whole` has every member that `part` has, in every object in it.
fn holds(whole: &Value, part: &Value) -> bool {
    match (whole, part) {
        (Value::Object(whole), Value::Object(part)) => {
            part.iter().all(|(name, value)| whole.get(name).is_some_and(|w| holds(w, value)))
        }
        (Value::Array(whole), Value::Array(part)) => {
            whole.len() == part.len() && whole.iter().zip(part).all(|(whole, part)| holds(whole, part))
        }
        (whole, part) => whole == part,
    }
}

/// A report in the form of `expect`, with the ids of its sends as `new:1`, `new:2` and so on. A state that is the one
/// before is no new state.
fn found(report: TurnReport, before: &Value) -> Value {
    let report = json!(TurnReportView::from(report));
    if report["kind"] != "returned" {
        let known = report["cause"] == json!(if report["retryable"] == true { "handler" } else { "refused" });
        assert!(known, "a case knows no such failure: {report}");
        return json!({"fails": {"reason": report["reason"], "retryable": report["retryable"]}});
    }
    let (state, effects) = (&report["state"], &report["effects"]);
    assert_eq!((&effects["watches"], &effects["controls"]), (&json!([]), &json!([])), "a flow has no such effects");
    let mut out = Map::new();
    if state["kind"] == "set" && state["value"] != *before {
        out.insert("state".to_owned(), state["value"].clone());
    }
    if state["kind"] == "stop" {
        out.insert("stop".to_owned(), json!(true));
    }
    for list in ["sends", "creates", "cancels"] {
        out.insert(list.to_owned(), effects[list].clone());
    }
    let sends = effects["sends"].as_array().unwrap();
    let new: HashMap<&str, usize> =
        sends.iter().enumerate().map(|(index, send)| (send["id"].as_str().unwrap(), index + 1)).collect();
    texts(&Value::Object(out), &|text| match new.get(text) {
        Some(n) => json!(format!("new:{n}")),
        None => json!(text),
    })
}

/// An expectation in the form that [`found`] gives, with what is left out of its sends and its creates.
fn expected(expect: Expect, before: &Value) -> Result<Value, String> {
    let Expect { state, stop, sends, creates, cancels, fails } = expect;
    if let Some(TurnFails { reason, retryable }) = fails {
        if state.is_some() || stop || !(sends.is_empty() && creates.is_empty() && cancels.is_empty()) {
            return Err("a turn that fails has no state and no effects".to_owned());
        }
        return Ok(json!({"fails": {"reason": reason, "retryable": retryable}}));
    }
    if state.as_ref() == Some(before) {
        return Err("a state that does not change is left out".to_owned());
    }
    let mut out = Map::new();
    if let Some(state) = state {
        out.insert("state".to_owned(), state);
    }
    if stop {
        out.insert("stop".to_owned(), json!(true));
    }
    let with = |list: Vec<Value>, defaults: Value| -> Value {
        list.into_iter()
            .map(|item| {
                let mut whole = defaults.clone();
                whole.as_object_mut().unwrap().extend(item.as_object().cloned().unwrap_or_default());
                whole
            })
            .collect()
    };
    out.insert("sends".to_owned(), with(sends, json!({"payload": {}, "headers": {}})));
    out.insert("creates".to_owned(), with(creates, json!({"child": false})));
    out.insert("cancels".to_owned(), Value::Array(cancels));
    Ok(Value::Object(out))
}

/// Whether `found` is `expected`, in which `{"$starts": "text"}` is any text that starts so.
fn matches(found: &Value, expected: &Value) -> bool {
    match (found, expected) {
        (Value::String(text), Value::Object(start)) => {
            start.len() == 1 && start.get("$starts").and_then(Value::as_str).is_some_and(|s| text.starts_with(s))
        }
        (Value::Object(found), Value::Object(expected)) => {
            found.len() == expected.len()
                && expected.iter().all(|(name, value)| found.get(name).is_some_and(|f| matches(f, value)))
        }
        (Value::Array(found), Value::Array(expected)) => {
            found.len() == expected.len() && found.iter().zip(expected).all(|(f, e)| matches(f, e))
        }
        (found, expected) => found == expected,
    }
}

fn file() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/flows.json");
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[tokio::test(start_paused = true)]
async fn every_case_of_the_flow_engine_passes() {
    match check(file()).await {
        Ok(count) => println!("{count} cases passed"),
        Err(problems) => panic!("{} problems:\n{}", problems.len(), problems.join("\n")),
    }
}

/// What the runner says about a file with the one case `replay-calls-only-the-new-step`, after `edit`.
async fn problems(edit: impl FnOnce(&mut Value)) -> String {
    let mut file = file();
    let mut only = |list: &str, member: &str, name: &str| {
        file[list].as_array_mut().unwrap().retain(|item| item[member] == name);
        assert_eq!(file[list].as_array().unwrap().len(), 1, "{list}: {name}");
    };
    only("rules", "id", "replay");
    only("cases", "name", "replay-calls-only-the-new-step");
    edit(&mut file);
    check(file).await.err().unwrap_or_default().join("\n")
}

#[tokio::test(start_paused = true)]
async fn the_runner_refuses_a_member_it_does_not_know() {
    assert_eq!(problems(|_| ()).await, "", "the case passes as it is");
    for (place, says) in [
        ("", "the file: unknown field `more`"),
        ("/rules/0", "the file: unknown field `more`"),
        ("/cases/0", "not a case: unknown field `more`"),
        ("/cases/0/flow", "not a case: unknown field `more`"),
        ("/cases/0/flow/run/0", "not a case: data did not match any variant"),
        ("/cases/0/message", "not a case: unknown field `more`"),
        ("/cases/0/calls/0", "not a case: unknown field `more`"),
        ("/cases/0/expect", "not a case: unknown field `more`"),
        ("/cases/0/expect/sends/0", "and the case expects"),
        ("/cases/0/expect/state", "and the case expects"),
        ("/cases/0/state", "the engine reads the state as"),
        ("/cases/0/state/journal/0", "the engine reads the state as"),
    ] {
        let found = problems(|file| file.pointer_mut(place).unwrap()["more"] = json!(1)).await;
        assert!(found.contains(says), "{place}: {found}");
    }
    let found = problems(|file| file["cases"][0]["message"]["payload"] = json!({"more": 1})).await;
    assert!(found.contains("the engine reads the payload as {}"), "{found}");
    let found = problems(|file| file["cases"][0]["calls"][0]["returns"] = json!({"$more": 1})).await;
    assert!(found.contains("calls has no form $more"), "{found}");
}

#[tokio::test(start_paused = true)]
async fn the_runner_refuses_calls_that_are_not_those_of_the_case() {
    let mail = json!({"key": "flows.case/r1/mail", "returns": true});
    let more = json!({"key": "flows.case/r1/more", "returns": true});
    for calls in [json!([]), json!([more]), json!([mail, more]), json!([more, mail]), json!([mail, mail])] {
        let found = problems(|file| file["cases"][0]["calls"] = calls.clone()).await;
        assert!(found.contains(r#"the turn made the calls ["flows.case/r1/mail"]"#), "{calls}: {found}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_runner_refuses_a_rule_without_a_case_and_a_case_without_a_rule() {
    let rule = json!({"id": "other", "title": "Another rule"});
    let found = problems(|file| file["rules"].as_array_mut().unwrap().push(rule)).await;
    assert_eq!(found, "the rule other has no case");
    let found = problems(|file| file["cases"][0]["rule"] = json!("other")).await;
    assert!(found.contains(r#"there is no rule "other""#) && found.contains("the rule replay has no case"), "{found}");
    let found = problems(|file| {
        let case = file["cases"][0].clone();
        file["cases"].as_array_mut().unwrap().push(case);
    })
    .await;
    assert!(found.contains("a case has a name of its own"), "{found}");
}

#[tokio::test(start_paused = true)]
async fn the_runner_refuses_an_expectation_that_the_turn_does_not_meet() {
    let differs = "and the case expects";
    for (place, value, says) in [
        ("/cases/0/expect/state/armed", json!(null), differs),
        ("/cases/0/expect/state/journal/1/at", json!("2027-01-01T00:00:01Z"), differs),
        ("/cases/0/expect/sends", json!([]), differs),
        ("/cases/0/expect/sends/0/id", json!("new:2"), differs),
        ("/cases/0/expect", json!({}), differs),
        ("/cases/0/expect", json!({"fails": {"reason": "no", "retryable": true}}), differs),
        ("/cases/0/expect", json!({"stop": true, "fails": {"reason": "no", "retryable": true}}), "no effects"),
    ] {
        let found = problems(|file| *file.pointer_mut(place).unwrap() = value.clone()).await;
        assert!(found.contains(says), "{place} = {value}: {found}");
    }
    let found = problems(|file| file["cases"][0]["expect"]["state"] = file["cases"][0]["state"].clone()).await;
    assert!(found.contains("a state that does not change is left out"), "{found}");
}
