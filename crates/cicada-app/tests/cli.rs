//! The operator commands against a real `actor_api()` server on a local port, in real time, through `App::run_with`
//! as the binary `cicada` runs them.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::Router;
use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use cicada::prelude::*;
use cicada::projection::{Projection, Rows, SourceActor};
use cicada::runtime::{ActorSystemBuilder, NodeConfig};
use cicada::store::MessageId;
use cicada_app::{App, AppError, Env, Exit};
use cicada_axum::actor_api;
use cicada_client::ActorClient;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::common::{no_config, run};

/// An account of a tenant, named `tenant:id`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Account {
    name: String,
}

impl ActorRef for Account {
    const TYPE: &'static str = "account";
    type Message = AccountMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum AccountMsg {
    Deposit {
        amount: i64,
    },
    Explode,
    /// Never finishes; only a cancel ends its turn.
    Hold,
    /// Creates the account `name` as a child of this one, with `labels` of its own.
    Open {
        name: String,
        #[serde(default)]
        labels: BTreeMap<String, String>,
    },
    /// Creates a chain of `depth` accounts below this one, each the child of the one before, its name this one's with
    /// `d` added.
    Deepen {
        depth: u32,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
struct AccountState {
    #[serde(default)]
    balance: i64,
}

struct AccountActor;

impl Actor for AccountActor {
    type Ref = Account;
    type State = AccountState;

    async fn handle(&self, turn: &mut Turn<Self>, message: AccountMsg) -> HandlerResult {
        match message {
            AccountMsg::Deposit { amount } => turn.state_mut().balance += amount,
            AccountMsg::Explode => return Err(HandlerError::msg("boom")),
            AccountMsg::Hold => std::future::pending::<()>().await,
            AccountMsg::Open { name, labels } => {
                let options = labels.into_iter().fold(CreateOptions::new(), |o, (n, v)| o.label(n, v));
                turn.create_child_with(&Account { name }, &AccountState::default(), options)?;
            }
            AccountMsg::Deepen { depth: 0 } => {}
            AccountMsg::Deepen { depth } => {
                let child = Account { name: format!("{}d", turn.self_ref().name) };
                turn.create_child(&child, &AccountState::default())?;
                turn.send(&child, AccountMsg::Deepen { depth: depth - 1 })?;
            }
        }
        Ok(())
    }
}

/// type `savings`: a message creates an account with 100.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Savings {
    name: String,
}

impl ActorRef for Savings {
    const TYPE: &'static str = "savings";
    type Message = AccountMsg;
}

struct SavingsActor;

impl Actor for SavingsActor {
    type Ref = Savings;
    type State = AccountState;

    fn create_on_send() -> Option<AccountState> {
        Some(AccountState { balance: 100 })
    }

    async fn handle(&self, turn: &mut Turn<Self>, message: AccountMsg) -> HandlerResult {
        if let AccountMsg::Deposit { amount } = message {
            turn.state_mut().balance += amount;
        }
        Ok(())
    }
}

/// type `maintenance.cleanup`, key `_`: a singleton that keeps no data.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Cleanup;

impl ActorRef for Cleanup {
    const TYPE: &'static str = "maintenance.cleanup";
    type Message = CleanupMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum CleanupMsg {
    Run,
}

struct CleanupActor;

impl Actor for CleanupActor {
    type Ref = Cleanup;
    type State = NoState;

    async fn handle(&self, _: &mut Turn<Self>, _: CleanupMsg) -> HandlerResult {
        Ok(())
    }
}

/// type `dead-letters`, key `_`: a singleton that takes the notifications of watches.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct DeadLetters;

impl ActorRef for DeadLetters {
    const TYPE: &'static str = "dead-letters";
    type Message = DeadLettersMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum DeadLettersMsg {
    Failed(cicada::Failed),
    Stopped(cicada::Stopped),
}

struct DeadLettersActor;

impl Actor for DeadLettersActor {
    type Ref = DeadLetters;
    type State = NoState;

    async fn handle(&self, _: &mut Turn<Self>, _: DeadLettersMsg) -> HandlerResult {
        Ok(())
    }
}

/// A started node hosting `account`, served on a random local port; its base URL.
async fn server_with(wrap: impl FnOnce(Router) -> Router) -> String {
    server_hosting(|node| node.host(AccountActor), wrap).await
}

/// A started node hosting what `host` adds, served on a random local port behind `wrap`; its base URL.
async fn server_hosting(
    host: impl FnOnce(ActorSystemBuilder) -> ActorSystemBuilder,
    wrap: impl FnOnce(Router) -> Router,
) -> String {
    server_on(cicada::Store::memory(), host, wrap).await
}

/// [`server_hosting`] on `store`.
async fn server_on(
    store: cicada::Store,
    host: impl FnOnce(ActorSystemBuilder) -> ActorSystemBuilder,
    wrap: impl FnOnce(Router) -> Router,
) -> String {
    // A short heartbeat, so a cancelled turn ends within the wait of `eventually_status`.
    let config = NodeConfig {
        poll_interval: Duration::from_millis(50),
        heartbeat_interval: Some(Duration::from_millis(200)),
        ..NodeConfig::default()
    };
    let system = host(ActorSystem::builder(store).config(config)).build();
    system.start().await.expect("the node starts");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a free port");
    let address = listener.local_addr().unwrap();
    let app = wrap(actor_api(system));
    tokio::spawn(async move { axum::serve(listener, app).await.expect("the server runs") });
    format!("http://{address}")
}

async fn server() -> String {
    server_with(|app| app).await
}

/// Runs `cicada <args>` with `env`; its output, or the error as text, as the binary prints it after `error: `.
async fn cicada_in(env: &Env, args: &[&str]) -> Result<String, String> {
    let all: Vec<&str> = std::iter::once("cicada").chain(args.iter().copied()).collect();
    run(App::new(), env, &all).await.map_err(|e| e.to_string())
}

/// Runs `cicada <args>` and expects a command line that cannot be used (exit code 2); its message.
async fn usage_error(args: &[&str]) -> String {
    let all: Vec<&str> = std::iter::once("cicada").chain(args.iter().copied()).collect();
    match run(App::new(), &no_config(), &all).await {
        Err(AppError::Usage(message)) => message,
        other => panic!("{args:?}: not a usage error: {other:?}"),
    }
}

/// Runs `cicada --server <server> <args>` and expects it to succeed.
async fn cicada(server: &str, args: &[&str]) -> String {
    let mut all = vec!["--server", server];
    all.extend(args);
    cicada_in(&no_config(), &all).await.unwrap_or_else(|e| panic!("cicada {args:?} failed: {e}"))
}

/// Runs `cicada --server <server> <args>` and expects it to fail; the error.
async fn cicada_fails(server: &str, args: &[&str]) -> String {
    let mut all = vec!["--server", server];
    all.extend(args);
    cicada_in(&no_config(), &all).await.expect_err("the command fails")
}

async fn json(server: &str, args: &[&str]) -> Value {
    let mut all = args.to_vec();
    all.extend(["-o", "json"]);
    serde_json::from_str(&cicada(server, &all).await).unwrap()
}

/// The message id printed by `send` or `retry`.
fn sent_id(output: &str) -> String {
    let value: Value = serde_json::from_str(output).unwrap();
    value["id"].as_str().unwrap().to_owned()
}

async fn eventually_status(server: &str, id: &str, status: &str) {
    for _ in 0..100 {
        if json(server, &["get", "message", id]).await["status"] == status {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("message {id} never reached {status}");
}

/// Waits until the server knows message `id`.
async fn eventually_known(server: &str, id: &str) {
    common::eventually("the message", || async {
        cicada_in(&no_config(), &["--server", server, "get", "message", id]).await.is_ok()
    })
    .await;
}

/// Data lines of a table (without the header).
fn rows(table: &str) -> Vec<&str> {
    table.lines().skip(1).collect()
}

#[tokio::test]
async fn stats_has_a_row_per_type_and_the_total() {
    let s = server_hosting(|node| node.host(AccountActor).host(DeadLettersActor), |app| app).await;
    cicada(&s, &["create", "actor", "account/acme:7", "--state", "{}"]).await;
    cicada(&s, &["create", "actor", "dead-letters/_", "--state", "{}"]).await;
    let sent = json(&s, &["send", "account/acme:7", "--type", "Explode", "--payload", "{}"]).await;
    eventually_status(&s, sent["id"].as_str().unwrap(), "failed").await;
    cicada(&s, &["pause", "account/acme:7"]).await;

    let table = cicada(&s, &["stats"]).await;
    let expected = "TYPE          ACTORS  PAUSED  RUNNING  PENDING  DUE  OLDEST-DUE  FAILED  OPEN\n\
                    account       1       1       0        0        0    -           1       1\n\
                    dead-letters  1       0       0        0        0    -           0       0\n\
                    *             2       1       0        0        0    -           1       1\n";
    assert_eq!(table, expected);

    let args = ["stats", "--prefix", "account/"];
    let counts = json(&s, &args).await;
    assert_eq!((&counts["paused"], &counts["failed"], &counts["openFailed"]), (&1.into(), &1.into(), &1.into()));
    assert_eq!(counts["types"][0]["type"], "account");
    assert_eq!(rows(&cicada(&s, &args).await).len(), 2, "the row of its type and the total");
    let yaml = cicada(&s, &["stats", "--prefix", "account/", "-o", "yaml"]).await;
    assert_eq!(serde_norway::from_str::<Value>(&yaml).unwrap(), counts);
    assert_eq!(rows(&cicada(&s, &["stats", "--prefix", "nothing/"]).await).len(), 1, "only the total");
}

#[tokio::test]
async fn get_actors_lists_the_paused_ones_or_the_others() {
    let s = server().await;
    for id in ["1", "2", "3"] {
        cicada(&s, &["create", "actor", &format!("account/{id}"), "--state", "{}"]).await;
    }
    cicada(&s, &["pause", "account/2"]).await;
    let listed = async |args: &[&str]| json(&s, &[&["get", "actors"], args].concat()).await;
    assert_eq!(listed(&["--paused"]).await, serde_json::json!(["account/2"]));
    assert_eq!(listed(&["--paused=true"]).await, serde_json::json!(["account/2"]));
    assert_eq!(listed(&["--paused=false"]).await, serde_json::json!(["account/1", "account/3"]));
    assert_eq!(listed(&["--paused", "--prefix", "account/3"]).await, serde_json::json!([]));
    assert!(usage_error(&["get", "actors", "--paused=maybe"]).await.contains("--paused"));
}

#[tokio::test]
async fn create_send_and_read_back() {
    let s = server().await;
    let created = cicada(&s, &["create", "actor", "account/acme:7", "--state", r#"{"balance":1}"#]).await;
    assert_eq!(created, "actor account/acme:7 created\n");
    assert!(cicada(&s, &["create", "actor", "account/acme:7", "--state", "{}"]).await.contains("left untouched"));

    let sent =
        cicada(&s, &["send", "account/acme:7", "--type", "Deposit", "--payload", r#"{"amount":5}"#, "-o", "json"]);
    let id = sent_id(&sent.await);
    eventually_status(&s, &id, "done").await;

    let actor = json(&s, &["get", "actor", "account/acme:7"]).await;
    assert_eq!(actor["state"]["balance"], 6);
    assert_eq!(actor["address"], "account/acme:7");

    let table = cicada(&s, &["get", "actor", "account/acme:7"]).await;
    assert!(table.starts_with("ADDRESS") && table.contains("account/acme:7"), "{table}");
    let wide = cicada(&s, &["get", "actor", "account/acme:7", "-o", "wide"]).await;
    assert!(wide.contains("STATE") && wide.contains(r#"{"balance":6}"#), "{wide}");

    let yaml = cicada(&s, &["describe", "actor", "account/acme:7"]).await;
    assert!(yaml.contains("address: account/acme:7") && yaml.contains("balance: 6"), "{yaml}");
    assert!(cicada(&s, &["describe", "message", &id]).await.contains("status: done"));
    assert!(cicada(&s, &["get", "message", &id, "-o", "yaml"]).await.contains("status: done"));

    assert_eq!(rows(&cicada(&s, &["get", "actors"]).await), ["account/acme:7  account  acme:7"]);
    let stats = json(&s, &["stats", "--prefix", "account/"]).await;
    assert_eq!((stats["actors"].as_u64(), stats["pending"].as_u64()), (Some(1), Some(0)));
    assert!(rows(&cicada(&s, &["get", "caused", &id]).await).is_empty());

    let plain =
        cicada(&s, &["send", "account/acme:7", "--type", "Deposit", "--payload", r#"{"amount":1}"#, "--id", "fixed"]);
    assert!(plain.await.starts_with("message fixed sent, due "));
    let again =
        cicada(&s, &["send", "account/acme:7", "--type", "Deposit", "--payload", r#"{"amount":1}"#, "--id", "fixed"]);
    assert_eq!(again.await, "message fixed already accepted\n");

    let at = "2999-01-01T00:00:00Z";
    let args = ["--id", "later", "--at", at, "--header", "k=v", "--correlation-id", "c1"];
    let send = ["send", "account/acme:7", "--type", "Deposit", "--payload", r#"{"amount":1}"#];
    let sent = cicada(&s, &[&send[..], &args].concat()).await;
    assert_eq!(sent, format!("message later sent, due {at}\n"));
    let later = json(&s, &["get", "message", "later"]).await;
    assert_eq!((later["message"]["deliverAt"].as_str(), later["status"].as_str()), (Some(at), Some("pending")));
    assert_eq!(
        (later["message"]["headers"]["k"].as_str(), later["message"]["correlationId"].as_str()),
        (Some("v"), Some("c1"))
    );
}

/// Runs `cicada --server <server> <args>`, which fails with exit code 1; what it wrote before that, and the error.
async fn cicada_fails_after(server: &str, args: &[&str]) -> (String, String) {
    let out = common::Out::default();
    let all = [&["cicada", "--server", server], args].concat();
    let app = App::new().run_with(common::args(&all), no_config(), out.clone(), std::future::pending());
    let error = app.await.expect_err("the command fails");
    assert_eq!(error.exit_code(), 1, "{error}");
    (out.text(), error.to_string())
}

#[tokio::test]
async fn a_send_that_waits_prints_the_outcome_and_fails_with_the_message() {
    let s = server().await;
    cicada(&s, &["create", "actor", "account/acme:7", "--state", "{}"]).await;
    let deposit = ["send", "account/acme:7", "--type", "Deposit", "--payload", r#"{"amount":5}"#, "--wait", "--id"];
    let done = cicada(&s, &[&deposit[..], &["m1"]].concat()).await;
    let lines: Vec<&str> = done.lines().collect();
    assert!(lines[0].starts_with("message m1 sent") && lines[1..] == ["message m1 done"], "{done}");
    assert_eq!(json(&s, &["get", "actor", "account/acme:7"]).await["state"]["balance"], 5, "it is handled");
    let done = json(&s, &[&deposit[..], &["m2"]].concat()).await;
    assert_eq!((&done["id"], &done["status"], &done["error"]), (&"m2".into(), &"done".into(), &Value::Null));

    let explode = ["send", "account/acme:7", "--type", "Explode", "--wait", "--id"];
    let (output, error) = cicada_fails_after(&s, &[&explode[..], &["m3"]].concat()).await;
    assert!(output.starts_with("message m3 sent") && output.lines().count() == 1, "{output}");
    assert!(error.starts_with("message m3 failed: ") && error.contains("boom"), "{error}");
    let (output, error) = cicada_fails_after(&s, &[&explode[..], &["m4", "-o", "json"]].concat()).await;
    let output: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(output["status"], "failed");
    assert!(output["error"].as_str().unwrap().contains("boom") && error.contains("boom"), "{output} {error}");
}

#[tokio::test]
async fn a_send_that_waits_for_a_message_nobody_handles_times_out_or_tells_how_it_left() {
    let s = server().await;
    cicada(&s, &["create", "actor", "account/acme:7", "--state", "{}"]).await;
    cicada(&s, &["pause", "account/acme:7"]).await;
    let send = |id: &'static str, wait: &'static str| ["send", "account/acme:7", "--type", "Hold", "--id", id, wait];
    let (output, error) = cicada_fails_after(&s, &send("m1", "--wait=1s")).await;
    assert!(output.starts_with("message m1 sent"), "{output}");
    assert_eq!(error, "timed out after 1s: message m1 is still pending");

    let args = send("m2", "--wait");
    let (waiting, ()) = tokio::join!(cicada_fails_after(&s, &args), async {
        eventually_known(&s, "m2").await;
        cicada(&s, &["cancel", "message", "m2"]).await;
    });
    assert_eq!(waiting.1, "message m2 was cancelled");
}

/// The JSON of a `send --wait` whose time runs out after a failed attempt has the error of that attempt, as the line has.
#[tokio::test]
async fn a_send_that_times_out_after_a_failed_attempt_gives_its_error_in_the_json_too() {
    let s = server().await;
    cicada(&s, &["create", "actor", "account/acme:7", "--state", "{}"]).await;
    let retried = SendOptions::new().id(MessageId::new("m1").unwrap());
    let retried = retried.retry(RetryPolicy::fixed(3, Duration::from_secs(3600)));
    let account = Account { name: "acme:7".into() };
    ActorClient::new(&s).send_with(&account, AccountMsg::Explode, retried).await.unwrap();
    // The same id again: the send finds the message, and waits for it.
    let args = ["send", "account/acme:7", "--type", "Explode", "--id", "m1", "--wait=1s", "-o", "json"];
    let (output, error) = cicada_fails_after(&s, &args).await;
    let output: Value = serde_json::from_str(&output).unwrap();
    assert_eq!((&output["status"], &output["error"]), (&"pending".into(), &"boom".into()), "{output}");
    assert_eq!(error, "timed out after 1s: message m1 is still pending; its last attempt failed: boom");
}

#[tokio::test]
async fn a_send_that_creates_leaves_an_existing_actor_alone() {
    let s = server().await;
    let deposit = ["send", "account/new", "--type", "Deposit", "--payload", r#"{"amount":5}"#, "--wait"];
    let absent = cicada_fails(&s, &deposit).await;
    assert!(absent.starts_with("404 "), "without --create: {absent}");
    let refused = cicada_fails(&s, &["send", "account/new", "--type", "Nope", "--create"]).await;
    assert!(refused.starts_with("422 "), "{refused}");
    assert_eq!(cicada_fails(&s, &["get", "actor", "account/new"]).await, "actor account/new not found");

    let create = [&deposit[..], &[r#"--create={"balance":1}"#]].concat();
    let first = cicada(&s, &create).await;
    assert!(first.starts_with("actor account/new created\nmessage "), "{first}");
    assert_eq!(json(&s, &["get", "actor", "account/new"]).await["state"]["balance"], 6);
    let second = cicada(&s, &create).await;
    assert!(second.starts_with("message "), "{second}");
    assert_eq!(json(&s, &["get", "actor", "account/new"]).await["state"]["balance"], 11, "the state is left alone");

    let empty = json(&s, &["send", "account/other", "--type", "Deposit", "--payload", r#"{"amount":5}"#, "--create"]);
    assert_eq!(empty.await["created"], true);
    assert_eq!(json(&s, &create).await["created"], false);
}

/// ADR 0118: a message alone creates an actor of a type with a first state. A state given with `--create` still is the
/// one the actor starts with, an actor that exists keeps its own, and a message of an unknown type creates nothing.
#[tokio::test]
async fn a_state_given_with_a_send_goes_before_the_first_state_of_the_type() {
    let s = server_hosting(|node| node.host(SavingsActor), |app| app).await;
    let send = async |name: &str, create: &[&str]| {
        let deposit = ["send", name, "--type", "Deposit", "--payload", r#"{"amount":5}"#, "--wait"];
        cicada(&s, &[&deposit[..], create].concat()).await
    };
    let balance = async |name: &str| json(&s, &["get", "actor", name]).await["state"]["balance"].clone();

    let given = send("savings/given", &[r#"--create={"balance":1}"#]).await;
    assert_eq!(balance("savings/given").await, 6, "{given}");
    assert!(given.starts_with("actor savings/given created\nmessage "), "{given}");
    let again = send("savings/given", &[r#"--create={"balance":50}"#]).await;
    assert!(again.starts_with("message "), "{again}");
    assert_eq!(balance("savings/given").await, 11, "the state is left alone");

    send("savings/empty", &["--create"]).await;
    assert_eq!(balance("savings/empty").await, 5, "without a value the state is {{}}");
    send("savings/plain", &[]).await;
    assert_eq!(balance("savings/plain").await, 105, "without --create the first state of the type");

    let refused = cicada_fails(&s, &["send", "savings/new", "--type", "Nope", "--create"]).await;
    assert!(refused.starts_with("422 "), "{refused}");
    assert_eq!(cicada_fails(&s, &["get", "actor", "savings/new"]).await, "actor savings/new not found");
}

/// A message id may hold any character but NUL. Human output shows its control characters escaped, so that the id
/// cannot drive the terminal; JSON keeps the id.
#[tokio::test]
async fn a_control_sequence_in_a_message_id_is_shown_escaped_and_json_keeps_the_id() {
    let s = server().await;
    let id = "m\u{1b}[2J\u{7f}\u{85}\u{9b}2J\r\n";
    let shows = |what: &str, output: &str, shown: &str| {
        assert!(output.contains(shown), "{what}: {output:?}");
        assert!(!output.chars().any(|c| c.is_control() && c != '\n'), "{what}: {output:?}");
    };
    let shown = "m\\u{1b}[2J\\u{7f}\\u{85}\\u{9b}2J\\r\\n";
    cicada(&s, &["create", "actor", "account/a", "--state", "{}"]).await;
    let send =
        ["send", "account/a", "--type", "Deposit", "--payload", r#"{"amount":1}"#, "--delay", "PT1H", "--id", id];
    shows("send", &cicada(&s, &send).await, shown);
    shows("send again", &cicada(&s, &send).await, shown);

    for args in [&["get", "messages"][..], &["get", "messages", "-o", "wide"], &["get", "message", id]] {
        let table = cicada(&s, args).await;
        assert_eq!(table.lines().count(), 2, "one row: {table:?}");
        shows("table", &table, shown);
    }

    let yaml = cicada(&s, &["describe", "message", id]).await;
    shows("describe", &yaml, "\\e[2J");
    assert_eq!(serde_norway::from_str::<Value>(&yaml).unwrap()["id"], id, "the YAML holds the id");

    let raw = cicada(&s, &["get", "messages", "-o", "json"]).await;
    assert!(raw.contains("\\u001b[2J") && !raw.contains('\u{1b}'), "{raw:?}");
    assert_eq!(serde_json::from_str::<Value>(&raw).unwrap()[0]["id"], id);

    shows("cancel", &cicada(&s, &["cancel", "message", id]).await, shown);
    shows("retry", &cicada(&s, &["retry", "message", id]).await, shown);
}

#[tokio::test]
async fn pending_messages_can_be_listed_moved_cancelled_and_purged() {
    let s = server().await;
    cicada(&s, &["create", "actor", "account/acme:1", "--state", "{}"]).await;
    let later = |id: &'static str| {
        let s = s.clone();
        async move {
            cicada(
                &s,
                &[
                    "send",
                    "account/acme:1",
                    "--type",
                    "Deposit",
                    "--payload",
                    r#"{"amount":1}"#,
                    "--delay",
                    "PT1H",
                    "--id",
                    id,
                ],
            )
            .await
        }
    };
    later("m1").await;
    later("m2").await;
    later("m3").await;

    assert_eq!(rows(&cicada(&s, &["get", "messages", "--prefix", "account/"]).await).len(), 3);
    let mailbox = cicada(&s, &["get", "mailbox", "account/acme:1"]).await;
    assert!(mailbox.starts_with("STATE") && mailbox.contains("pending") && mailbox.contains("in 59m"), "{mailbox}");

    assert_eq!(cicada(&s, &["cancel", "message", "m1"]).await, "message m1 cancelled\n");
    assert!(cicada_fails(&s, &["cancel", "message", "m1"]).await.contains("already finished"));

    assert_eq!(cicada(&s, &["pause", "account/acme:1"]).await, "actor account/acme:1 paused\n");
    assert_eq!(json(&s, &["get", "actor", "account/acme:1"]).await["paused"], true);
    assert_eq!(cicada(&s, &["deliver-now", "m2"]).await, "message m2 due now\n");
    assert_eq!(json(&s, &["get", "message", "m2"]).await["status"], "pending", "paused: nothing runs");
    assert_eq!(cicada(&s, &["resume", "account/acme:1"]).await, "actor account/acme:1 resumed\n");
    eventually_status(&s, "m2", "done").await;

    assert_eq!(cicada(&s, &["purge", "account/acme:1"]).await, "1 messages of actor account/acme:1 purged\n");
    let purged = cicada(&s, &["get", "outcomes", "--status", "purged"]).await;
    assert!(purged.contains("m3") && purged.contains("purged"), "{purged}");
    assert_eq!(cicada(&s, &["delete", "actor", "account/acme:1"]).await, "actor account/acme:1 deleted\n");
}

/// The recipe of the operations guide for a state that no longer decodes (ADR 0143), command by command.
#[tokio::test]
async fn the_state_of_an_actor_is_repaired_from_a_file_and_what_failed_is_retried() {
    let store = cicada::Store::memory();
    let s = server_on(store.clone(), |node| node.host(AccountActor), |app| app).await;
    // As a build with another state type left it: a node that does not host the type cannot decode it.
    let other = ActorSystem::builder(store).build();
    let address = Account { name: "acme:7".into() }.address().unwrap();
    let broken = other.create_actor(&address, serde_json::json!({"balance": "ten"})).await.unwrap();
    assert_eq!(broken, cicada::CreateActorResult::Created);
    let deposit = ["send", "account/acme:7", "--type", "Deposit", "--payload"];
    cicada(&s, &[&deposit[..], &[r#"{"amount":1}"#, "--id", "f1"]].concat()).await;
    eventually_status(&s, "f1", "failed").await;

    cicada(&s, &["pause", "account/acme:7"]).await;
    cicada(&s, &[&deposit[..], &[r#"{"amount":2}"#, "--id", "w1"]].concat()).await;
    assert!(cicada_fails(&s, &["get", "turn", "account/acme:7"]).await.contains("not found"), "no turn runs");
    let actor = json(&s, &["get", "actor", "account/acme:7"]).await;
    assert_eq!((&actor["state"]["balance"], &actor["version"]), (&"ten".into(), &0.into()));

    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("state.json");
    let file = file.to_str().unwrap();
    let replace =
        |version: &'static str| ["replace", "state", "account/acme:7", "--file", file, "--expected-version", version];
    assert!(cicada_fails(&s, &replace("0")).await.starts_with(&format!("cannot read {file}")));
    std::fs::write(file, "{balance: 10}").unwrap();
    assert!(cicada_fails(&s, &replace("0")).await.starts_with(&format!("{file} is not JSON")));
    std::fs::write(file, r#"{"balance": "11"}"#).unwrap();
    assert!(cicada_fails(&s, &replace("0")).await.contains("does not match the registered schema"));
    std::fs::write(file, r#"{"balance": 10}"#).unwrap();
    assert!(cicada_fails(&s, &replace("4")).await.contains("account/acme:7 has version 0, not 4"));
    assert_eq!(cicada(&s, &replace("0")).await, "state of actor account/acme:7 replaced, now version 1\n");
    let now = json(&s, &replace("1")).await;
    assert_eq!((&now["version"], &now["paused"]), (&2.into(), &true.into()), "-o json gives the actor");

    cicada(&s, &["resume", "account/acme:7"]).await;
    eventually_status(&s, "w1", "done").await;
    let retried = cicada(&s, &["retry", "messages", "--address", "account/acme:7", "--since", "2000-01-01T00:00:00Z"]);
    assert_eq!(retried.await, "1 messages retried\n");
    common::eventually("the retried deposit", async || {
        json(&s, &["get", "actor", "account/acme:7"]).await["state"]["balance"] == 13
    })
    .await;

    let absent = ["replace", "state", "account/none", "--file", file, "--expected-version", "0"];
    assert_eq!(cicada_fails(&s, &absent).await, "actor account/none not found");
    assert!(usage_error(&["replace", "state", "account/a", "--file", file]).await.contains("--expected-version"));
}

/// `pause type` holds every actor of a type, also one created later, beside the pause of one actor (ADR 0140).
#[tokio::test]
async fn a_type_is_paused_and_resumed_beside_its_actors() {
    let s = server().await;
    assert_eq!(cicada(&s, &["pause", "type", "account"]).await, "type account paused\n");
    assert_eq!(rows(&cicada(&s, &["get", "types"]).await), ["account  1        true    5"]);
    let deposit = ["--type", "Deposit", "--payload", r#"{"amount":1}"#];
    for id in ["1", "2"] {
        let actor = format!("account/acme:{id}");
        cicada(&s, &["create", "actor", &actor, "--state", "{}"]).await;
        cicada(&s, &[&["send", &actor, "--id", id][..], &deposit].concat()).await;
    }
    cicada(&s, &["pause", "account/acme:2"]).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(json(&s, &["get", "message", "1"]).await["status"], "pending", "created during the pause");

    assert_eq!(cicada(&s, &["resume", "type", "account"]).await, "type account resumed\n");
    eventually_status(&s, "1", "done").await;
    assert_eq!(json(&s, &["get", "message", "2"]).await["status"], "pending", "this actor is paused by itself");
    cicada(&s, &["resume", "account/acme:2"]).await;
    eventually_status(&s, "2", "done").await;

    // A flag of the program may stand before the target.
    assert_eq!(cicada(&s, &["pause", "-o", "json", "type", "account"]).await, "type account paused\n");
    for command in ["pause", "resume"] {
        assert_eq!(cicada_fails(&s, &[command, "type", "ghost"]).await, "type ghost not found");
        assert!(usage_error(&[command]).await.contains("ACTOR"), "{command} needs a target");
        assert!(usage_error(&[command, "account"]).await.contains("account"), "a type without the word `type`");
        usage_error(&[command, "account/acme:1", "type", "account"]).await;
        usage_error(&[command, "type"]).await;
    }
}

/// `pause actors`, `resume actors` and `delete actors`, by filter and by address.
#[tokio::test]
async fn many_actors_are_paused_resumed_and_deleted() {
    let s = server().await;
    for (key, tenant) in [("1", "acme"), ("2", "acme"), ("3", "bolt")] {
        let tenant = format!("tenant={tenant}");
        cicada(&s, &["create", "actor", &format!("account/{key}"), "--state", "{}", "--label", &tenant]).await;
    }
    let acme = ["--prefix", "account/", "--label", "tenant=acme"];
    assert_eq!(cicada(&s, &[&["pause", "actors"][..], &acme].concat()).await, "2 actors paused\n");
    assert_eq!(json(&s, &["get", "actors", "--paused"]).await, serde_json::json!(["account/1", "account/2"]));
    assert_eq!(
        cicada(&s, &["resume", "actors", "--actor", "account/2", "--actor", "account/9"]).await,
        "1 actors resumed\n"
    );
    let resumed = json(&s, &["resume", "actors", "--label", "tenant=acme"]).await;
    assert_eq!(resumed, serde_json::json!({"affected": 1, "more": false}));

    assert_eq!(cicada_fails(&s, &["delete", "type", "account"]).await, "type account is in use: actors of it exist");
    assert_eq!(cicada(&s, &[&["delete", "actors", "--yes"][..], &acme].concat()).await, "2 actors deleted\n");
    assert_eq!(cicada(&s, &["get", "actors"]).await.lines().count(), 2, "the header and account/3");
    assert_eq!(cicada(&s, &["delete", "actors", "-y", "--prefix", "account/"]).await, "1 actors deleted\n");
    assert_eq!(cicada(&s, &["delete", "type", "account"]).await, "type account removed\n");
    // As `--prefix "$TYPE"` with a variable that is not set.
    let empty = usage_error(&["delete", "actors", "--yes", "--prefix", ""]).await;
    assert!(empty.contains("--prefix"), "{empty}");
}

/// Without a terminal nobody can answer, so `delete actors` needs `--yes` and deletes nothing without it.
#[tokio::test]
async fn delete_actors_without_a_terminal_needs_a_yes() {
    let s = server().await;
    cicada(&s, &["create", "actor", "account/1", "--state", "{}"]).await;
    let server = s.clone();
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_cicada"))
            .args(["--server", &server, "delete", "actors", "--prefix", "account/"])
            .env("CICADA_CONFIG", "/nonexistent/cicada/config.toml")
            .env_remove("CICADA_CONTEXT")
            .env_remove("CICADA_TOKEN")
            .stdin(std::process::Stdio::null())
            .output()
            .expect("cicada runs")
    })
    .await
    .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    let why = "error: nothing was deleted: there is no terminal to ask on; --yes deletes without a question\n";
    assert_eq!(stderr, why);
    assert_eq!(json(&s, &["get", "actors"]).await, serde_json::json!(["account/1"]));
}

/// `--address` is one actor, and `--prefix` also takes the longer addresses.
#[tokio::test]
async fn the_outcomes_of_one_actor_are_listed_by_its_address() {
    let s = server().await;
    for (id, actor) in [("e1", "account/acme:2"), ("e2", "account/acme:21"), ("e3", "account/acme:2")] {
        cicada(&s, &["create", "actor", actor, "--state", "{}"]).await;
        cicada(&s, &["send", actor, "--type", "Explode", "--id", id]).await;
        eventually_status(&s, id, "failed").await;
    }
    for (by, ids) in [("--prefix", &["e3", "e2", "e1"][..]), ("--address", &["e3", "e1"])] {
        let listed = json(&s, &["get", "outcomes", by, "account/acme:2", "--desc", "--limit", "1", "--all"]).await;
        assert_eq!(listed.as_array().unwrap().iter().map(|o| &o["id"]).collect::<Vec<_>>(), ids, "{by}");
    }
    let both = usage_error(&["get", "outcomes", "--address", "account/acme:2", "--prefix", "account/"]).await;
    assert!(both.contains("--address") && both.contains("--prefix"), "{both}");
}

/// The filters of the listings, and what a failure tells after its retry.
#[tokio::test]
async fn outcomes_and_messages_are_listed_by_their_filters() {
    let s = server().await;
    cicada(&s, &["create", "actor", "account/acme:2", "--state", "{}"]).await;
    let send = async |id: &str, args: &[&str]| {
        cicada(&s, &[&["send", "account/acme:2", "--id", id], args].concat()).await;
        eventually_status(&s, id, if id.starts_with('e') { "failed" } else { "done" }).await;
    };
    send("e1", &["--type", "Explode", "--correlation-id", "req 1"]).await;
    send("d1", &["--type", "Deposit", "--payload", r#"{"amount":1}"#, "--correlation-id", "req 1"]).await;
    send("e2", &["--type", "Explode"]).await;
    let ids = async |args: &[&str]| -> Vec<String> {
        let listed = json(&s, &[&["get"], args].concat()).await;
        listed.as_array().unwrap().iter().map(|o| o["id"].as_str().unwrap().to_owned()).collect()
    };
    let ended = json(&s, &["get", "message", "e2"]).await;
    let (node, until) = (ended["node"].as_str().unwrap(), ended["finishedAt"].as_str().unwrap());
    assert_eq!(ids(&["outcomes", "--type", "Explode"]).await, ["e1", "e2"]);
    assert_eq!(ids(&["outcomes", "--type", "Explode", "--limit", "1"]).await, ["e1"]);
    assert_eq!(ids(&["outcomes", "--correlation-id", "req 1"]).await, ["e1", "d1"]);
    assert_eq!(ids(&["outcomes", "--error-contains", "boom", "--node", node]).await, ["e1", "e2"]);
    assert_eq!(ids(&["outcomes", "--until", until]).await, ["e1", "d1"]);

    cicada(&s, &["pause", "account/acme:2"]).await;
    let retried = sent_id(&cicada(&s, &["retry", "message", "e1", "-o", "json"]).await);
    assert_eq!(ids(&["outcomes", "--status", "failed", "--handled", "false"]).await, ["e2"]);
    let handled = cicada(&s, &["get", "outcomes", "--handled", "true", "-o", "wide"]).await;
    assert!(handled.contains("RETRIED-BY") && handled.contains(&retried) && handled.contains(node), "{handled}");

    assert_eq!(ids(&["messages", "--type", "Explode"]).await, std::slice::from_ref(&retried));
    assert!(ids(&["messages", "--type", "Deposit"]).await.is_empty());
    assert!(ids(&["messages", "--overdue"]).await.is_empty(), "a paused actor waits for no capacity");
    assert_eq!(ids(&["messages", "--correlation-id", "req 1"]).await, [retried]);
    let bad = usage_error(&["get", "outcomes", "--handled", "maybe"]).await;
    assert!(bad.contains("--handled") && bad.contains("true, false"), "{bad}");
}

#[tokio::test]
async fn failed_messages_are_listed_and_retried() {
    let s = server().await;
    cicada(&s, &["create", "actor", "account/acme:2", "--state", "{}"]).await;
    for id in ["e1", "e2", "e3"] {
        cicada(&s, &["send", "account/acme:2", "--type", "Explode", "--id", id]).await;
        eventually_status(&s, id, "failed").await;
    }
    let failed = cicada(&s, &["get", "outcomes", "--status", "failed"]).await;
    assert_eq!(rows(&failed).len(), 3);
    assert!(failed.contains("boom"), "{failed}");
    for (extra, ids) in [(&["--desc"][..], &["e3", "e2", "e1"][..]), (&["--desc", "--limit", "1"], &["e3"])] {
        let listed = json(&s, &[&["get", "outcomes", "--status", "failed"], extra].concat()).await;
        assert_eq!(listed.as_array().unwrap().iter().map(|o| &o["id"]).collect::<Vec<_>>(), ids, "{extra:?}");
    }
    for (since, count) in [("2000-01-01T00:00:00Z", 3), ("2999-01-01T00:00:00Z", 0)] {
        let outcomes = cicada(&s, &["get", "outcomes", "--status", "failed", "--since", since]).await;
        assert_eq!(rows(&outcomes).len(), count, "since {since}");
    }

    let retried = sent_id(&cicada(&s, &["retry", "message", "e1", "-o", "json"]).await);
    assert_ne!(retried, "e1");
    let caused = json(&s, &["get", "message", &retried]).await;
    assert_eq!(caused["message"]["causedBy"], "e1");

    let bulk = json(&s, &["retry", "messages", "--id", "e2", "--id", "e3"]).await;
    assert_eq!((bulk["affected"].as_u64(), bulk["more"].as_bool()), (Some(2), Some(false)));

    // The copies fail too. A listing shows what the same filter takes; one is dismissed, and only its id sends it.
    let open = ["--type", "Explode", "--error-contains", "boom", "--address", "account/acme:2"];
    let listing = [&["get", "outcomes", "--status", "failed", "--handled", "false"][..], &open].concat();
    common::eventually("the copies to fail", async || json(&s, &listing).await.as_array().unwrap().len() == 3).await;
    let shown = json(&s, &listing).await;
    let (first, last) = (shown[0]["id"].as_str().unwrap(), shown[2]["finishedAt"].as_str().unwrap());
    assert_eq!(cicada(&s, &["dismiss", "message", first]).await, format!("message {first} dismissed\n"));
    let again = cicada_fails(&s, &["dismiss", "message", first]).await;
    assert!(again.contains("was dismissed before"), "{again}");
    let one = cicada(&s, &[&["dismiss", "messages", "--until", last][..], &open].concat()).await;
    assert_eq!(one, "1 messages dismissed\n");
    assert_eq!(cicada(&s, &[&["retry", "messages"][..], &open].concat()).await, "1 messages retried\n");
    assert_eq!(cicada(&s, &["retry", "messages", "--id", first]).await, "1 messages retried\n");

    for id in ["d1", "d2"] {
        cicada(
            &s,
            &[
                "send",
                "account/acme:2",
                "--type",
                "Deposit",
                "--payload",
                r#"{"amount":1}"#,
                "--delay",
                "PT1H",
                "--id",
                id,
            ],
        )
        .await;
    }
    let cancelled = cicada(&s, &["cancel", "messages", "--prefix", "account/acme:2", "--type", "Deposit"]).await;
    assert_eq!(cancelled, "2 messages cancelled\n");
}

#[tokio::test]
async fn missing_items_and_api_errors_fail_with_a_message() {
    let s = server().await;
    assert_eq!(cicada_fails(&s, &["get", "actor", "account/nobody:1"]).await, "actor account/nobody:1 not found");
    assert_eq!(cicada_fails(&s, &["get", "message", "nope"]).await, "message nope not found");
    assert_eq!(cicada_fails(&s, &["get", "mailbox", "account/nobody:1"]).await, "actor account/nobody:1 not found");
    assert_eq!(cicada_fails(&s, &["get", "caused", "nope"]).await, "message nope not found");
    assert_eq!(cicada_fails(&s, &["retry", "message", "nope"]).await, "message nope not found");
    assert_eq!(cicada_fails(&s, &["pause", "account/nobody:1"]).await, "actor account/nobody:1 not found");
    assert!(cicada_fails(&s, &["cancel", "turn", "account/nobody:1"]).await.contains("no turn is running"));

    let unknown_type = cicada_fails(&s, &["create", "actor", "ghost/x", "--state", "{}"]).await;
    assert!(unknown_type.starts_with("404 "), "{unknown_type}");
    cicada(&s, &["create", "actor", "account/acme:3", "--state", "{}"]).await;
    let bad_message = cicada_fails(&s, &["send", "account/acme:3", "--type", "Nope"]).await;
    assert!(bad_message.starts_with("422 "), "{bad_message}");

    assert!(cicada_fails("http://127.0.0.1:1", &["health"]).await.contains("HTTP request failed"));
}

/// http-schema-check: a node that does not host the type refuses a payload or a state that does not match its schema,
/// and the command prints the detail.
#[tokio::test]
async fn a_refusal_by_the_schema_on_a_node_that_does_not_host_the_type_prints_its_detail() {
    let store = cicada::Store::memory();
    ActorSystem::builder(store.clone()).host(AccountActor).build().initialize().await.unwrap();
    let send_only = ActorSystem::builder(store).build();
    send_only.start().await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a free port");
    let s = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, actor_api(send_only)).await.expect("the server runs") });

    let state = cicada_fails(&s, &["create", "actor", "account/acme:1", "--state", r#"{"balance":"lots"}"#]).await;
    assert_eq!(state, "422 Invalid state: State does not match the registered schema; GET /types/account has it");
    cicada(&s, &["create", "actor", "account/acme:1", "--state", "{}"]).await;
    let payload =
        cicada_fails(&s, &["send", "account/acme:1", "--type", "Deposit", "--payload", r#"{"amount":"ten"}"#]).await;
    let expected =
        "422 Invalid payload: Payload of 'Deposit' does not match the registered schema; GET /types/account has it";
    assert_eq!(payload, expected);
}

#[tokio::test]
async fn nodes_types_and_health() {
    let s = server().await;
    // The node writes its row as it starts; wait for it rather than read the list once.
    common::eventually("the node row", || async {
        json(&s, &["get", "nodes"]).await.as_array().is_some_and(|n| !n.is_empty())
    })
    .await;
    let nodes = json(&s, &["get", "nodes"]).await;
    let node = nodes[0]["id"].as_str().unwrap().to_owned();
    assert_eq!(nodes[0]["status"], "alive");
    assert_eq!(nodes[0]["cicadaVersion"], env!("CARGO_PKG_VERSION"));
    assert!(nodes[0].get("label").is_none(), "no label is left out: {nodes}");
    let listed = cicada(&s, &["get", "nodes"]).await;
    let header: Vec<&str> = listed.lines().next().unwrap().split_whitespace().collect();
    assert_eq!(header[..3], ["ID", "HOSTNAME", "STATUS"], "{listed}");
    let table = cicada(&s, &["get", "node", &node, "-o", "wide"]).await;
    assert!(table.contains("HOSTED") && table.contains("account"), "{table}");
    assert!(table.contains("HOSTNAME") && table.contains("VERSION") && table.contains("LABEL"), "{table}");
    let table = cicada(&s, &["get", "node", &node]).await;
    let (_, settings) = table.split_once("\n\n").expect("the settings below the row");
    let settings: Vec<Vec<&str>> = settings.lines().map(|line| line.split_whitespace().collect()).collect();
    assert_eq!(
        settings,
        [
            ["SETTING", "VALUE"],
            ["store", "memory"],
            ["concurrency", "16"],
            ["leaseTtl", "PT30S"],
            ["heartbeatInterval", "PT0.200S"],
            ["defaultMaxTurn", "PT15M"],
            ["maxLostClaims", "5"],
            ["outcomeRetention", "PT168H"],
            ["shutdownGracePeriod", "PT30S"],
        ]
    );
    assert_eq!(nodes[0]["settings"]["maxLostClaims"], 5);
    let described = cicada(&s, &["describe", "node", &node]).await;
    assert!(described.contains("turns: []") && described.contains("  concurrency: 16"), "{described}");
    assert!(rows(&cicada(&s, &["get", "turns"]).await).is_empty());
    assert!(cicada_fails(&s, &["get", "turn", "account/acme:1"]).await.contains("not found"));

    assert_eq!(rows(&cicada(&s, &["get", "types"]).await), ["account  1        false   5"]);
    assert!(
        rows(&cicada(&s, &["get", "type", "account", "-o", "wide"]).await)[0]
            .starts_with("account  1        false   Deepen,Deposit,")
    );
    let account = json(&s, &["get", "type", "account"]).await;
    assert_eq!((account["name"].as_str(), account["messages"]["Hold"].is_object()), (Some("account"), true));
    assert_eq!(cicada_fails(&s, &["get", "type", "ghost"]).await, "type ghost not found");
    assert!(cicada(&s, &["describe", "type", "account"]).await.contains("Deposit:"));
    assert_eq!(cicada(&s, &["health"]).await, format!("{s} is healthy\n"));

    cicada(&s, &["create", "actor", "account/acme:4", "--state", "{}"]).await;
    assert!(cicada_fails(&s, &["delete", "type", "account"]).await.contains("in use"));
    cicada(&s, &["delete", "actor", "account/acme:4"]).await;
    assert_eq!(cicada(&s, &["delete", "type", "account"]).await, "type account removed\n");
    assert_eq!(cicada_fails(&s, &["delete", "type", "account"]).await, "type account not found");
}

#[tokio::test]
async fn a_running_turn_is_shown_and_cancelled() {
    let s = server().await;
    cicada(&s, &["create", "actor", "account/acme:5", "--state", "{}"]).await;
    cicada(&s, &["send", "account/acme:5", "--type", "Hold", "--id", "h1"]).await;
    eventually_status(&s, "h1", "running").await;

    let turn = json(&s, &["get", "turn", "account/acme:5"]).await;
    assert_eq!((turn["messageId"].as_str(), turn["cancelRequested"].as_bool()), (Some("h1"), Some(false)));
    assert_eq!(rows(&cicada(&s, &["get", "turns", "--prefix", "account/"]).await).len(), 1);
    let node = turn["node"].as_str().unwrap();
    let detail = json(&s, &["get", "node", node]).await;
    assert_eq!((detail["id"].as_str(), detail["turns"][0]["messageId"].as_str()), (Some(node), Some("h1")));
    let yaml = cicada(&s, &["get", "node", node, "-o", "yaml"]).await;
    assert!(yaml.contains("turns:") && yaml.contains("messageId: h1"), "{yaml}");

    let cancelled = cicada(&s, &["cancel", "turn", "account/acme:5"]).await;
    assert_eq!(cancelled, "turn on actor account/acme:5 asked to cancel\n");
    eventually_status(&s, "h1", "cancelled").await;
    assert!(cicada_fails(&s, &["get", "turn", "account/acme:5"]).await.contains("not found"));
}

/// Scenario: Children as a table.
#[tokio::test]
async fn the_children_of_an_actor_are_listed_one_row_each_and_a_child_shows_its_parent() {
    let s = server().await;
    cicada(&s, &["create", "actor", "account/b1", "--state", "{}"]).await;
    for name in ["b1:1", "b1:0"] {
        let payload = format!(r#"{{"name":"{name}"}}"#);
        let id =
            sent_id(&cicada(&s, &["send", "account/b1", "--type", "Open", "--payload", &payload, "-o", "json"]).await);
        eventually_status(&s, &id, "done").await;
    }
    let table = cicada(&s, &["get", "children", "account/b1"]).await;
    assert!(table.starts_with("ADDRESS"), "{table}");
    let lines = rows(&table);
    assert_eq!(lines.len(), 2, "{table}");
    assert!(lines[0].starts_with("account/b1:0") && lines[1].starts_with("account/b1:1"), "in address order: {table}");
    assert_eq!(rows(&cicada(&s, &["get", "children", "account/b1", "--limit", "1"]).await).len(), 1);
    assert_eq!(
        json(&s, &["get", "children", "account/b1", "--limit", "1", "--all"]).await.as_array().unwrap().len(),
        2
    );

    assert_eq!(json(&s, &["get", "actor", "account/b1:0"]).await["parent"], "account/b1");
    assert!(cicada(&s, &["describe", "actor", "account/b1:0"]).await.contains("parent: account/b1"));
    let wide = cicada(&s, &["get", "actor", "account/b1:0", "-o", "wide"]).await;
    assert!(wide.contains("PARENT") && wide.contains("account/b1 "), "{wide}");
    assert_eq!(json(&s, &["get", "actor", "account/b1"]).await["parent"], Value::Null);

    assert_eq!(cicada(&s, &["delete", "actor", "account/b1"]).await, "actor account/b1 deleted\n");
    assert!(cicada_fails(&s, &["get", "actor", "account/b1:0"]).await.contains("not found"), "the children went too");
}

/// Scenario: Operator diagnosis (ADR 0052): a pin given at create shows in the view, the wide table and describe; an
/// existing actor keeps its pin; a pinned actor's messages wait in its mailbox while no node with that id runs; a pin
/// beyond its bounds is a usage error.
#[tokio::test]
async fn an_actor_created_with_a_pin_shows_it_and_its_messages_wait_in_its_mailbox() {
    let s = server().await;
    let created = cicada(&s, &["create", "actor", "account/vm1", "--state", "{}", "--pinned-to", "host-a"]).await;
    assert_eq!(created, "actor account/vm1 created\n");
    let again = cicada(&s, &["create", "actor", "account/vm1", "--state", "{}", "--pinned-to", "host-b"]).await;
    assert!(again.contains("left untouched"), "{again}");
    assert_eq!(json(&s, &["get", "actor", "account/vm1"]).await["pinnedTo"], "host-a", "the first pin stays");
    assert!(cicada(&s, &["describe", "actor", "account/vm1"]).await.contains("pinnedTo: host-a"));
    let wide = cicada(&s, &["get", "actor", "account/vm1", "-o", "wide"]).await;
    assert!(wide.contains("PINNED-TO") && wide.contains("host-a"), "{wide}");
    cicada(&s, &["create", "actor", "account/free", "--state", "{}"]).await;
    assert_eq!(json(&s, &["get", "actor", "account/free"]).await["pinnedTo"], Value::Null);

    let payload = r#"{"name":"x"}"#;
    let id = sent_id(&cicada(&s, &["send", "account/vm1", "--type", "Open", "--payload", payload, "-o", "json"]).await);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(json(&s, &["get", "message", &id]).await["status"], "pending", "no node with id host-a runs");
    let mailbox = cicada(&s, &["get", "mailbox", "account/vm1"]).await;
    assert!(mailbox.contains(&id), "{mailbox}");

    let long = "x".repeat(201);
    for bad in ["", long.as_str(), "a\0b"] {
        let error = usage_error(&["create", "actor", "account/vm2", "--state", "{}", "--pinned-to", bad]).await;
        assert!(error.contains("--pinned-to"), "{error}");
    }
}

/// Labels (ADR 0098): `create actor --label` gives the actor its labels, which `get actor -o json` and `describe actor`
/// show; an existing actor keeps its own; a bad label is a usage error.
#[tokio::test]
async fn an_actor_created_with_labels_shows_them_and_a_bad_label_is_a_usage_error() {
    let s = server().await;
    let args = ["create", "actor", "account/l1", "--state", "{}", "--label", "repo=monorepo", "--label", "q=a=b"];
    assert_eq!(cicada(&s, &args).await, "actor account/l1 created\n");
    let labels = serde_json::json!({"q": "a=b", "repo": "monorepo"});
    assert_eq!(json(&s, &["get", "actor", "account/l1"]).await["labels"], labels);
    let again = cicada(&s, &["create", "actor", "account/l1", "--state", "{}", "--label", "repo=other"]).await;
    assert!(again.contains("left untouched"), "{again}");
    assert_eq!(json(&s, &["get", "actor", "account/l1"]).await["labels"], labels, "the first labels stay");
    let described = cicada(&s, &["describe", "actor", "account/l1"]).await;
    assert!(described.contains("labels:") && described.contains("repo: monorepo"), "{described}");
    cicada(&s, &["create", "actor", "account/plain", "--state", "{}"]).await;
    assert_eq!(json(&s, &["get", "actor", "account/plain"]).await["labels"], serde_json::json!({}));

    for bad in ["repo", "Repo=x", "repo="] {
        let error = usage_error(&["create", "actor", "account/l2", "--state", "{}", "--label", bad]).await;
        assert!(error.contains("--label"), "{error}");
    }
}

/// Scenarios: Filter across types; Every label must match; Refuse a malformed filter (the command line). `get actors
/// --label` lists only the actors with every label, with or without a prefix and over pages; a bad label or a name
/// given twice is a usage error for every command that gives or takes labels.
#[tokio::test]
async fn get_actors_lists_only_the_actors_with_every_label() {
    let s = server().await;
    for (key, labels) in [("acme:1", ["repo=monorepo", "finding=f1"]), ("acme:2", ["repo=monorepo", "finding=f2"])] {
        cicada(
            &s,
            &[
                "create",
                "actor",
                &format!("account/{key}"),
                "--state",
                "{}",
                "--label",
                labels[0],
                "--label",
                labels[1],
            ],
        )
        .await;
    }
    cicada(&s, &["create", "actor", "account/other:1", "--state", "{}", "--label", "repo=monorepo"]).await;
    cicada(&s, &["create", "actor", "account/plain", "--state", "{}"]).await;

    let listed = |args: &'static [&'static str]| {
        let s = s.clone();
        async move {
            let mut all = vec!["get", "actors"];
            all.extend(args);
            json(&s, &all).await.as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_owned()).collect::<Vec<_>>()
        }
    };
    assert_eq!(listed(&["--label", "repo=monorepo"]).await, ["account/acme:1", "account/acme:2", "account/other:1"]);
    assert_eq!(listed(&["--label", "repo=monorepo", "--label", "finding=f1"]).await, ["account/acme:1"]);
    assert_eq!(listed(&["--prefix", "account/o", "--label", "repo=monorepo"]).await, ["account/other:1"]);
    assert_eq!(listed(&["--label", "repo=monorepo", "--limit", "1", "--all"]).await.len(), 3, "over pages");
    assert!(listed(&["--label", "finding=f3"]).await.is_empty());
    assert_eq!(listed(&[]).await.len(), 4, "no label lists every actor");
    let table = cicada(&s, &["get", "actors", "--label", "finding=f2"]).await;
    let lines = rows(&table);
    assert!(lines.len() == 1 && lines[0].starts_with("account/acme:2 "), "{table}");

    for bad in ["repo", "Repo=x", "repo="] {
        let error = usage_error(&["get", "actors", "--label", bad]).await;
        assert!(error.contains("--label"), "{error}");
    }
    for command in
        [&["get", "actors"][..], &["create", "actor", "account/l3", "--state", "{}"], &["run", "flows.onboarding/l3"]]
    {
        let mut args = command.to_vec();
        args.extend(["--label", "repo=a", "--label", "repo=b"]);
        let error = usage_error(&args).await;
        assert!(error.contains("--label") && error.contains("given twice"), "{error}");
    }
}

/// Scenario: An older server ignores the filter. Against a server that answers without `Cicada-Label-Filter: applied`,
/// `get actors --label` fails with exit code 1 and says so; `get actors` without a label lists as before.
#[tokio::test]
async fn get_actors_with_a_label_fails_against_a_server_that_ignores_the_filter() {
    let s = server_with(|router| {
        router.layer(middleware::from_fn(|req: Request, next: Next| async move {
            let mut response = next.run(req).await;
            response.headers_mut().remove(cicada::api::LABEL_FILTER_HEADER);
            response
        }))
    })
    .await;
    cicada(&s, &["create", "actor", "account/acme:1", "--state", "{}", "--label", "repo=monorepo"]).await;
    let all = ["cicada", "--server", s.as_str(), "get", "actors", "--label", "repo=monorepo"];
    let error = run(App::new(), &no_config(), &all).await.unwrap_err();
    assert_eq!(error.exit_code(), 1, "{error}");
    assert!(error.to_string().contains("the server ignored the label filter"), "{error}");
    assert_eq!(rows(&cicada(&s, &["get", "actors"]).await).len(), 1, "without a label, no error");
}

/// Scenario: The command line (watches).
#[tokio::test]
async fn watches_are_set_listed_and_removed_on_the_command_line() {
    let s = server_hosting(|node| node.host(AccountActor).host(DeadLettersActor), |app| app).await;
    cicada(&s, &["create", "actor", "dead-letters/_", "--state", "{}"]).await;
    let set = cicada(&s, &["create", "watch", "--target", "billing", "--watcher", "dead-letters/_"]).await;
    assert_eq!(set, "watch of dead-letters/_ on billing set\n");
    let again = cicada(&s, &["create", "watch", "--target", "billing", "--watcher", "dead-letters/_"]).await;
    assert!(again.contains("left untouched"), "{again}");
    cicada(&s, &["create", "watch", "--target", "*", "--watcher", "dead-letters/_"]).await;

    let table = cicada(&s, &["get", "watches"]).await;
    assert!(table.starts_with("TARGET") && table.contains("WATCHER"), "{table}");
    let lines = rows(&table);
    assert_eq!(lines.len(), 2, "{table}");
    assert!(lines[1].starts_with("billing") && lines[1].contains("dead-letters/_"), "{table}");
    let filtered = json(&s, &["get", "watches", "--target", "billing", "--watcher", "dead-letters/_"]).await;
    assert_eq!(filtered, serde_json::json!([{"target": "billing", "watcher": "dead-letters/_"}]));
    assert_eq!(rows(&cicada(&s, &["get", "watches", "--limit", "1"]).await).len(), 1);
    assert_eq!(json(&s, &["get", "watches", "--limit", "1", "--all"]).await.as_array().unwrap().len(), 2);

    let absent = cicada_fails(&s, &["create", "watch", "--target", "billing", "--watcher", "account/x"]).await;
    assert!(absent.contains("404"), "{absent}");
    cicada(&s, &["create", "actor", "account/x", "--state", "{}"]).await;
    let refused = cicada_fails(&s, &["create", "watch", "--target", "billing", "--watcher", "account/x"]).await;
    assert!(refused.contains("422"), "an account cannot watch: {refused}");
    assert!(usage_error(&["get", "watches", "--target", "a//b"]).await.contains("--target"), "no target");

    let removed = cicada(&s, &["delete", "watch", "--target", "billing", "--watcher", "dead-letters/_"]).await;
    assert_eq!(removed, "watch of dead-letters/_ on billing removed\n");
    assert_eq!(rows(&cicada(&s, &["get", "watches"]).await).len(), 1);
}

/// A watch that is not stored: `run` fails, which the binary turns into exit code 1.
#[tokio::test]
async fn deleting_a_watch_that_does_not_exist_fails() {
    let s = server_hosting(|node| node.host(DeadLettersActor), |app| app).await;
    let error = cicada_fails(&s, &["delete", "watch", "--target", "billing", "--watcher", "dead-letters/_"]).await;
    assert_eq!(error, "watch of dead-letters/_ on billing not found");
}

/// A notification is marked in the view of a message.
#[tokio::test]
async fn the_view_of_a_message_shows_whether_it_is_a_notification() {
    let s = server_hosting(|node| node.host(AccountActor).host(DeadLettersActor), |app| app).await;
    cicada(&s, &["create", "actor", "dead-letters/_", "--state", "{}"]).await;
    cicada(&s, &["create", "actor", "account/w", "--state", "{}"]).await;
    cicada(&s, &["create", "watch", "--target", "account/w", "--watcher", "dead-letters/_"]).await;
    let id = sent_id(&cicada(&s, &["send", "account/w", "--type", "Explode", "-o", "json"]).await);
    eventually_status(&s, &id, "failed").await;
    assert_eq!(json(&s, &["get", "message", &id]).await["message"]["notification"], false);
    let mut told = Value::Null;
    for _ in 0..100 {
        told = json(&s, &["get", "outcomes", "--prefix", "dead-letters/"]).await;
        if !told.as_array().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let notification = told[0]["id"].as_str().expect("a notification").to_owned();
    assert_eq!(told[0]["message"]["notification"], true);
    let wide = cicada(&s, &["get", "message", &notification, "-o", "wide"]).await;
    assert!(wide.contains("NOTIFICATION") && wide.trim_end().ends_with("true"), "{wide}");
}

/// claim-limit, Scenario: The view of a message (the column `LOST`). A node that hosts nothing serves the store, so only
/// the dead nodes of the test claim the message.
#[tokio::test]
async fn the_wide_table_of_messages_shows_their_lost_claims() {
    let store = cicada::Store::memory();
    ActorSystem::builder(store.clone()).host(AccountActor).build().initialize().await.unwrap();
    let system = ActorSystem::builder(store.clone()).build();
    system.start().await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a free port");
    let s = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, actor_api(system)).await.expect("the server runs") });
    cicada(&s, &["create", "actor", "account/lost", "--state", "{}"]).await;
    cicada(&s, &["send", "account/lost", "--type", "Deposit", "--payload", r#"{"amount":1}"#]).await;
    let types = std::collections::BTreeSet::from([cicada::TypeName::parse("account").unwrap()]);
    let lease = Duration::from_millis(50);
    for _ in 0..3 {
        // A node claims the message and dies; its lease runs out. The next claim counts it lost.
        cicada_test::claim_and_abandon(&store, &types, lease, 1).await.unwrap();
        tokio::time::sleep(lease * 2).await;
    }
    let table = cicada(&s, &["get", "messages", "--prefix", "account/", "-o", "wide"]).await;
    let header: Vec<&str> = table.lines().next().unwrap().split_whitespace().collect();
    let row: Vec<&str> = rows(&table)[0].split_whitespace().collect();
    let column = |name: &str| header.iter().position(|h| *h == name).unwrap_or_else(|| panic!("{name}: {table}"));
    assert_eq!((row[column("ATTEMPT")], row[column("LOST")]), ("3", "2"), "{table}");
    let narrow = cicada(&s, &["get", "messages", "--prefix", "account/"]).await;
    assert!(!narrow.contains("LOST"), "only the wide table: {narrow}");
}

/// A missing actor: `run` fails, which the binary turns into exit code 1.
#[tokio::test]
async fn the_children_of_an_actor_that_does_not_exist_fail() {
    let s = server().await;
    assert_eq!(cicada_fails(&s, &["get", "children", "account/nobody:1"]).await, "actor account/nobody:1 not found");
}

/// Sends `Open` to `parent` for the child `name` with `labels` of its own, and waits until the child is there.
async fn open(server: &str, parent: &str, name: &str, labels: &[(&str, &str)]) {
    let labels: BTreeMap<_, _> = labels.iter().copied().collect();
    let payload = serde_json::json!({"name": name, "labels": labels}).to_string();
    let sent = cicada(server, &["send", parent, "--type", "Open", "--payload", &payload, "-o", "json"]).await;
    eventually_status(server, &sent_id(&sent), "done").await;
}

/// Scenarios: A tree of three levels; JSON. Children in address order under their parents, each with only the labels
/// that differ from its parent's, the top with all of its own; `-o json` and `-o yaml` nest them with every label.
#[tokio::test]
async fn get_tree_prints_an_actor_and_everything_under_it() {
    let s = server().await;
    cicada(&s, &["create", "actor", "account/t", "--state", "{}", "--label", "repo=r", "--label", "team=x"]).await;
    open(&s, "account/t", "t:b", &[("kind", "b")]).await;
    open(&s, "account/t", "t:a", &[("kind", "a")]).await;
    open(&s, "account/t:a", "t:a:x", &[("step", "x")]).await;

    let tree = cicada(&s, &["get", "tree", "account/t"]).await;
    let expected = "\
account/t            repo=r team=x
├─ account/t:a       kind=a
│  └─ account/t:a:x  step=x
└─ account/t:b       kind=b
";
    assert_eq!(tree, expected);
    assert_eq!(cicada(&s, &["get", "tree", "account/t", "-o", "wide"]).await, expected, "wide is the same");
    let below = cicada(&s, &["get", "tree", "account/t:a"]).await;
    assert_eq!(below, "account/t:a       kind=a repo=r team=x\n└─ account/t:a:x  step=x\n", "from a child down");

    let json = json(&s, &["get", "tree", "account/t"]).await;
    let labels = |kind: &str| serde_json::json!({"kind": kind, "repo": "r", "team": "x"});
    assert_eq!(
        json,
        serde_json::json!({
            "address": "account/t",
            "labels": {"repo": "r", "team": "x"},
            "children": [
                {
                    "address": "account/t:a",
                    "labels": labels("a"),
                    "children": [{
                        "address": "account/t:a:x",
                        "labels": {"kind": "a", "repo": "r", "step": "x", "team": "x"},
                        "children": [],
                    }],
                },
                {"address": "account/t:b", "labels": labels("b"), "children": []},
            ],
        })
    );
    let yaml = cicada(&s, &["get", "tree", "account/t", "-o", "yaml"]).await;
    let yaml: Value = serde_norway::from_str(&yaml).unwrap();
    assert_eq!(yaml, json, "yaml holds the same object");
}

/// Scenario: The limit. `--max` counts the actors in all; the walk stops there, says so on its last line and in JSON,
/// and exits 0; a limit the tree fits in exactly prints no such line.
#[tokio::test]
async fn get_tree_stops_at_its_limit_and_says_so() {
    let pages = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen = pages.clone();
    let s = server_with(move |router| {
        router.layer(middleware::from_fn(move |req: Request, next: Next| {
            if req.uri().path().ends_with("/children") {
                seen.lock().unwrap().push(req.uri().query().unwrap_or_default().to_owned());
            }
            next.run(req)
        }))
    })
    .await;
    cicada(&s, &["create", "actor", "account/m", "--state", "{}"]).await;
    for i in 0..10 {
        open(&s, "account/m", &format!("m:{i}"), &[]).await;
    }
    let tree = cicada(&s, &["get", "tree", "account/m", "--max", "5"]).await;
    assert_eq!(*pages.lock().unwrap(), ["limit=4"], "one page asking for what is left, and no read after the stop");
    let lines: Vec<&str> = tree.lines().collect();
    assert_eq!(lines.len(), 6, "{tree}");
    assert_eq!(lines[1..5], ["├─ account/m:0", "├─ account/m:1", "├─ account/m:2", "└─ account/m:3"], "{tree}");
    assert_eq!(lines[5], "… stopped at 5 actors; raise --max");
    assert_eq!(json(&s, &["get", "tree", "account/m", "--max", "5"]).await["stopped"], true);

    let all = cicada(&s, &["get", "tree", "account/m", "--max", "11"]).await;
    assert_eq!(all.lines().count(), 11, "11 actors fit exactly: {all}");
    assert!(!all.contains("stopped"), "{all}");
    assert!(json(&s, &["get", "tree", "account/m", "--max", "11"]).await.get("stopped").is_none());
    let one = cicada(&s, &["get", "tree", "account/m", "--max", "1"]).await;
    assert_eq!(one, "account/m\n… stopped at 1 actor; raise --max\n");
    assert!(usage_error(&["get", "tree", "account/m", "--max", "0"]).await.contains("--max"));
}

/// Scenario: From the root. `--root` starts at the top of the parents, reads the given actor's branch before its
/// siblings, so `--max` does not hide it, and marks it; an actor without a parent is its own top.
#[tokio::test]
async fn get_tree_from_the_root_holds_the_path_to_the_given_actor_and_marks_it() {
    let s = server().await;
    cicada(&s, &["create", "actor", "account/g", "--state", "{}"]).await;
    for i in 0..5 {
        open(&s, "account/g", &format!("g:{i}"), &[]).await;
    }
    open(&s, "account/g:4", "g:4:x", &[]).await;

    let tree = cicada(&s, &["get", "tree", "account/g:4:x", "--root", "--max", "3"]).await;
    let expected = "account/g\n└─ account/g:4\n   └─ account/g:4:x ◀\n… stopped at 3 actors; raise --max\n";
    assert_eq!(tree, expected);
    let json = json(&s, &["get", "tree", "account/g:4:x", "--root", "--max", "3"]).await;
    assert_eq!(json["address"], "account/g");
    assert_eq!(json["stopped"], true);
    let given = &json["children"][0]["children"][0];
    assert_eq!((&given["address"], &given["given"]), (&Value::from("account/g:4:x"), &Value::Bool(true)));
    assert!(json["children"][0].get("given").is_none(), "only the given actor is marked");

    let whole = cicada(&s, &["get", "tree", "account/g:4:x", "--root"]).await;
    let lines: Vec<&str> = whole.lines().collect();
    assert_eq!(lines.len(), 7, "{whole}");
    assert_eq!(lines[5..], ["└─ account/g:4", "   └─ account/g:4:x ◀"], "printed in address order: {whole}");
    let top = cicada(&s, &["get", "tree", "account/g", "--root", "--max", "1"]).await;
    assert_eq!(top, "account/g ◀\n… stopped at 1 actor; raise --max\n");
    assert_eq!(
        cicada(&s, &["get", "tree", "account/g:4:x"]).await,
        "account/g:4:x\n",
        "without --root: from the actor"
    );
}

/// Scenario: An absent actor. It fails as `get actor` does, with and without `--root`.
#[tokio::test]
async fn get_tree_of_an_absent_actor_fails() {
    let s = server().await;
    for args in [&["get", "tree", "account/nobody"][..], &["get", "tree", "account/nobody", "--root"]] {
        let all: Vec<&str> = ["cicada", "--server", s.as_str()].into_iter().chain(args.iter().copied()).collect();
        let error = run(App::new(), &no_config(), &all).await.unwrap_err();
        assert_eq!(error.exit_code(), 1, "{error}");
        assert_eq!(error.to_string(), "actor account/nobody not found");
    }
}

/// Scenario: A gone child; and a gone parent under `--root`. The read of `account/vanish` answers as for an actor that
/// does not exist, as if it were deleted after its parent listed it: the child is printed with `(gone)` and no
/// children, and `--root` starts at the highest actor read.
#[tokio::test]
async fn get_tree_prints_a_gone_child_and_root_stops_below_a_gone_parent() {
    let s = server_with(|router| {
        router.layer(middleware::from_fn(|mut req: Request, next: Next| async move {
            if req.uri().path() == "/actors/account/vanish" {
                *req.uri_mut() = "/actors/account/never".parse().unwrap();
            }
            next.run(req).await
        }))
    })
    .await;
    cicada(&s, &["create", "actor", "account/hold", "--state", "{}"]).await;
    open(&s, "account/hold", "kept", &[("k", "1")]).await;
    open(&s, "account/hold", "vanish", &[("k", "2")]).await;
    open(&s, "account/vanish", "below", &[]).await;

    let tree = cicada(&s, &["get", "tree", "account/hold"]).await;
    assert_eq!(tree, "account/hold\n├─ account/kept           k=1\n└─ account/vanish (gone)\n");
    let json = json(&s, &["get", "tree", "account/hold"]).await;
    let gone = serde_json::json!({"address": "account/vanish", "labels": {}, "gone": true, "children": []});
    assert_eq!(json["children"][1], gone);

    let root = cicada(&s, &["get", "tree", "account/below", "--root"]).await;
    assert_eq!(root, "account/below ◀  k=2\n", "the tree starts at the highest actor read");
}

/// `--root` follows at most 64 parents up: a deeper actor fails with exit code 1; 64 are followed.
#[tokio::test]
async fn get_tree_from_the_root_fails_past_64_parents() {
    let s = server().await;
    cicada(&s, &["create", "actor", "account/c", "--state", "{}"]).await;
    let deepen = ["send", "account/c", "--type", "Deepen", "--payload", r#"{"depth":65}"#];
    cicada(&s, &deepen).await;
    let deepest = format!("account/c{}", "d".repeat(65));
    for _ in 0..200 {
        if cicada_in(&no_config(), &["--server", &s, "get", "actor", &deepest]).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let error = cicada_fails(&s, &["get", "tree", &deepest, "--root"]).await;
    assert!(error.contains("more than 64 parents"), "{error}");
    let below_64 = format!("account/c{}", "d".repeat(64));
    let tree = cicada(&s, &["get", "tree", &below_64, "--root", "--max", "1"]).await;
    assert_eq!(tree, "account/c\n… stopped at 1 actor; raise --max\n", "64 parents up is the top");
}

#[tokio::test]
async fn a_listing_shows_one_page_unless_all() {
    let s = server().await;
    for id in 1..=3 {
        cicada(&s, &["create", "actor", &format!("account/page:{id}"), "--state", "{}"]).await;
    }
    assert_eq!(rows(&cicada(&s, &["get", "actors", "--limit", "2"]).await).len(), 2);
    assert_eq!(rows(&cicada(&s, &["get", "actors", "--limit", "2", "--all"]).await).len(), 3);
    assert_eq!(json(&s, &["get", "actors", "--limit", "1", "--all"]).await.as_array().unwrap().len(), 3);
}

/// A node hosting `maintenance.cleanup` that counts the requests it gets; its base URL and the count.
async fn counting_cleanup_server() -> (String, Arc<AtomicUsize>) {
    let requests = Arc::new(AtomicUsize::new(0));
    let counter = requests.clone();
    let count = middleware::from_fn(move |request: Request, next: Next| {
        counter.fetch_add(1, Ordering::SeqCst);
        next.run(request)
    });
    (server_hosting(|node| node.host(CleanupActor), |app| app.layer(count)).await, requests)
}

#[tokio::test]
async fn the_command_line_without_a_state_names_it_and_sends_no_request() {
    let (s, requests) = counting_cleanup_server().await;
    let error = cicada_fails(&s, &["create", "actor", "maintenance.cleanup/_"]).await;
    assert!(error.contains("--state"), "{error}");
    assert_eq!(requests.load(Ordering::SeqCst), 0, "no request reached the node");
}

#[tokio::test]
async fn the_command_line_with_a_state_creates_the_actor_with_it() {
    let (s, _) = counting_cleanup_server().await;
    let created = cicada(&s, &["create", "actor", "maintenance.cleanup/_", "--state", "{}"]).await;
    assert_eq!(created, "actor maintenance.cleanup/_ created\n");
    assert_eq!(json(&s, &["get", "actor", "maintenance.cleanup/_"]).await["state"], serde_json::json!({}));
}

async fn require_token(request: Request, next: Next) -> Response {
    match request.headers().get(header::AUTHORIZATION) {
        Some(value) if value == "Bearer t1" => next.run(request).await,
        _ => StatusCode::UNAUTHORIZED.into_response(),
    }
}

#[tokio::test]
async fn contexts_come_from_the_config_file_and_carry_the_token() {
    let s = server_with(|app| app.layer(middleware::from_fn(require_token))).await;
    let dir = tempfile::tempdir().unwrap();
    let env = Env::from([("CICADA_CONFIG".to_owned(), dir.path().join("config.toml").display().to_string())]);

    assert!(cicada_in(&env, &["config", "set-context", "x"]).await.unwrap_err().contains("--server"));

    cicada_in(&env, &["config", "set-context", "local", "--server", &s, "--token", "t1"]).await.unwrap();
    cicada_in(&env, &["config", "set-context", "other", "--server", "http://127.0.0.1:1"]).await.unwrap();
    assert_eq!(cicada_in(&env, &["config", "current-context"]).await.unwrap(), "local\n", "the first becomes current");
    let contexts = cicada_in(&env, &["config", "get-contexts"]).await.unwrap();
    assert!(contexts.contains(&format!("*        local  {s}")), "{contexts}");

    assert_eq!(cicada_in(&env, &["health"]).await.unwrap(), format!("{s} is healthy\n"));
    let refused = cicada_in(&env, &["--token", "wrong", "health"]).await.unwrap_err();
    assert!(refused.starts_with("401 "), "{refused}");

    assert!(cicada_in(&env, &["config", "use-context", "nope"]).await.unwrap_err().contains("'nope'"));
    cicada_in(&env, &["config", "use-context", "other"]).await.unwrap();
    assert!(cicada_in(&env, &["health"]).await.unwrap_err().contains("HTTP request failed"));
    assert!(cicada_in(&env, &["--context", "local", "health"]).await.is_ok());
    assert!(cicada_in(&env, &["--context", "nope", "health"]).await.unwrap_err().contains("'nope'"));
}

/// cli, Scenarios: A blank token stored by set-context. A blank token variable, over HTTP.
#[tokio::test]
async fn a_blank_token_is_stored_as_none_and_a_blank_variable_gives_way_to_the_context() {
    let s = server_with(|app| app.layer(middleware::from_fn(require_token))).await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("config.toml");
    let mut env = Env::from([("CICADA_CONFIG".to_owned(), file.display().to_string())]);

    cicada_in(&env, &["config", "set-context", "dev", "--server", "http://dev", "--token", "  "]).await.unwrap();
    cicada_in(&env, &["config", "set-context", "local", "--server", &s, "--token", " t1\n"]).await.unwrap();
    let config: toml::Table = std::fs::read_to_string(&file).unwrap().parse().unwrap();
    let token = |name: &str| config["contexts"][name].get("token").map(|t| t.as_str().unwrap().to_owned());
    assert_eq!(token("dev"), None, "a blank token is not stored");
    assert_eq!(token("local").as_deref(), Some("t1"), "stored trimmed");

    env.insert("CICADA_CONTEXT".into(), "local".into());
    env.insert("CICADA_TOKEN".into(), "  ".into());
    assert_eq!(cicada_in(&env, &["health"]).await.unwrap(), format!("{s} is healthy\n"), "the context's token");
    env.insert("CICADA_TOKEN".into(), " t1\n".into());
    assert_eq!(cicada_in(&env, &["--token", "", "health"]).await.unwrap(), format!("{s} is healthy\n"), "trimmed");
}

/// Scenario: The name in a hint. The help and the usage errors name it too.
#[tokio::test]
async fn the_hints_the_help_and_the_usage_errors_name_the_binary_as_it_was_called() {
    let help = run(App::new(), &no_config(), &["myapp", "--help"]).await.unwrap();
    assert!(help.contains("Usage: myapp [OPTIONS] <COMMAND>"), "{help}");
    let Err(AppError::Usage(usage)) = run(App::new(), &no_config(), &["myapp", "nope"]).await else {
        panic!("a usage error")
    };
    assert!(usage.contains("unrecognized subcommand 'nope'") && usage.contains("Usage: myapp"), "{usage}");
    let twice = ["myapp", "get", "actors", "--label", "repo=a", "--label", "repo=b"];
    let Err(AppError::Usage(usage)) = run(App::new(), &no_config(), &twice).await else { panic!("a usage error") };
    assert!(
        usage.contains("given twice") && usage.contains("Usage: myapp get actors"),
        "the check of the labels too: {usage}"
    );
    assert!(!usage.contains("cicada"), "{usage}");

    let env = Env::from([("CICADA_CONFIG".to_owned(), "/nonexistent/c.toml".to_owned())]);
    let error = run(App::new(), &env, &["/usr/local/bin/myapp", "config", "current-context"]).await.unwrap_err();
    assert_eq!(error.exit_code(), 1, "{error}");
    assert!(error.to_string().contains("`myapp config use-context`"), "{error}");
    assert!(!error.to_string().contains("cicada config"), "{error}");
}

/// Scenario: The version.
#[tokio::test]
async fn the_version_is_the_hosts_text_or_the_crates() {
    let given = run(App::new().version("myapp 1.2.3"), &no_config(), &["myapp", "--version"]).await.unwrap();
    assert_eq!(given, "myapp 1.2.3\n");
    let given = run(App::new().version("myapp 1.2.3"), &no_config(), &["myapp", "get", "-V"]).await.unwrap();
    assert_eq!(given, "myapp 1.2.3\n", "every command takes it");
    let own = run(App::new(), &no_config(), &["myapp", "--version"]).await.unwrap();
    assert_eq!(own, format!("cicada-app {}\n", env!("CARGO_PKG_VERSION")));
}

/// Scenario: The version of the plain binary.
#[test]
fn the_plain_binary_prints_cicada_and_its_version() {
    let output =
        std::process::Command::new(env!("CARGO_BIN_EXE_cicada")).arg("--version").output().expect("cicada runs");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&output.stdout), format!("cicada {}\n", env!("CARGO_PKG_VERSION")));
}

/// cli, Scenario: A path that is a symlink.
#[cfg(unix)]
#[tokio::test]
async fn a_config_path_that_is_a_symlink_is_written_through() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("dotfiles/cicada.toml");
    std::fs::create_dir_all(real.parent().unwrap()).unwrap();
    std::fs::write(&real, "[contexts.old]\nserver = \"http://old\"\n").unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o644)).unwrap();
    let link = dir.path().join("config.toml");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let env = Env::from([("CICADA_CONFIG".to_owned(), link.display().to_string())]);

    cicada_in(&env, &["config", "set-context", "local", "--server", "http://localhost:8080"]).await.unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the path is still a symlink");
    let text = std::fs::read_to_string(&real).unwrap();
    assert!(text.contains("[contexts.local]") && text.contains("[contexts.old]"), "{text}");
    assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(cicada_in(&env, &["config", "current-context"]).await.unwrap(), "local\n");
}

/// cli, Scenario: A relative link, and one whose target is not there.
#[cfg(unix)]
#[tokio::test]
async fn a_relative_link_to_a_file_that_is_not_there_gets_its_target_next_to_the_link() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("links")).unwrap();
    let link = dir.path().join("links/config.toml");
    std::os::unix::fs::symlink("../store/cicada.toml", &link).unwrap();
    let env = Env::from([("CICADA_CONFIG".to_owned(), link.display().to_string())]);

    cicada_in(&env, &["config", "set-context", "local", "--server", "http://localhost:8080"]).await.unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the path is still a symlink");
    let target = dir.path().join("store/cicada.toml");
    assert!(std::fs::read_to_string(&target).unwrap().contains("[contexts.local]"), "relative to the link's folder");
    assert_eq!(cicada_in(&env, &["config", "current-context"]).await.unwrap(), "local\n");
}

/// cli, Scenario: Built without the feature (runs with `cargo test -p cicada-app`).
#[cfg(not(feature = "tui"))]
#[tokio::test]
async fn without_the_feature_tui_is_a_command_the_binary_does_not_know() {
    let usage = usage_error(&["--server", "http://127.0.0.1:1", "tui"]).await;
    assert!(usage.contains("unrecognized subcommand 'tui'"), "{usage}");
}

/// cli, Scenario: Built with the feature. `cicada tui` without a terminal is an error, not a panic, which shows that the
/// terminal UI starts. Skipped where `/dev/tty` opens, so it never takes over a developer's screen; it runs in CI, which
/// has no terminal.
#[cfg(all(unix, feature = "tui"))]
#[test]
fn the_tui_without_a_terminal_fails_cleanly() {
    if std::fs::File::open("/dev/tty").is_ok() {
        eprintln!("skipped: a terminal is attached");
        return;
    }
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_cicada"))
        .args(["--server", "http://127.0.0.1:1", "tui"])
        .env("CICADA_CONFIG", "/nonexistent/cicada/config.toml")
        .env_remove("CICADA_CONTEXT")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("cicada runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.starts_with("error: cannot start the terminal UI"), "{stderr}");
    assert!(output.stdout.is_empty(), "stdout: {:?}", String::from_utf8_lossy(&output.stdout));
}

/// The arguments of the host command `run` in these tests.
#[derive(Debug, clap::Args)]
struct RunArgs {
    /// The task file.
    file: String,
}

/// What the host's `run` was called with, in order.
type Calls = Arc<std::sync::Mutex<Vec<String>>>;

/// An app hosting `account` with the host command `run`, which records its file and then returns `result`.
fn run_app(result: Result<(), &'static str>) -> (App, Calls) {
    let calls = Calls::default();
    let seen = calls.clone();
    let app = App::new().host(AccountActor).command("launch", "Run a task file", move |args: RunArgs, _| async move {
        seen.lock().unwrap().push(args.file);
        result.map_err(anyhow::Error::msg)
    });
    (app, calls)
}

/// app, Scenario: A host command runs. Scenario: A host command fails. Scenario: Arguments the host's type refuses.
#[tokio::test]
async fn a_host_command_runs_with_its_arguments_and_its_result_is_the_exit_code() {
    let (app, calls) = run_app(Ok(()));
    assert_eq!(run(app, &no_config(), &["myapp", "launch", "task.toml"]).await.unwrap(), "");
    assert_eq!(*calls.lock().unwrap(), ["task.toml"]);

    let (app, calls) = run_app(Err("the run failed"));
    let error = run(app, &no_config(), &["myapp", "launch", "task.toml"]).await.unwrap_err();
    assert!(matches!(error, AppError::Failed(_)) && error.exit_code() == 1, "{error:?}");
    assert_eq!(error.to_string(), "the run failed");
    assert_eq!(*calls.lock().unwrap(), ["task.toml"]);

    let (app, calls) = run_app(Ok(()));
    let Err(AppError::Usage(usage)) = run(app, &no_config(), &["myapp", "launch"]).await else {
        panic!("a usage error")
    };
    assert!(usage.contains("<FILE>") && usage.contains("Usage: myapp launch"), "{usage}");
    assert!(calls.lock().unwrap().is_empty(), "run is not called");
}

/// app, Scenario: The help lists it.
#[tokio::test]
async fn the_help_lists_a_host_command_before_help() {
    let help = run(run_app(Ok(())).0, &no_config(), &["myapp", "--help"]).await.unwrap();
    let commands: Vec<&str> = help
        .split("Commands:\n")
        .nth(1)
        .unwrap()
        .lines()
        .take_while(|l| l.starts_with("  "))
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    assert_eq!(commands[commands.len() - 2..], ["launch", "help"], "{help}");
    assert!(help.contains("Run a task file"), "{help}");
}

/// app, Scenario: A host command without types.
#[tokio::test]
async fn a_binary_without_types_runs_its_host_command_and_still_has_no_serve() {
    let calls = Calls::default();
    let seen = calls.clone();
    let app = || {
        let seen = seen.clone();
        App::new().command("launch", "Run a task file", move |args: RunArgs, _| async move {
            seen.lock().unwrap().push(args.file);
            Ok(())
        })
    };
    run(app(), &no_config(), &["myapp", "launch", "task.toml"]).await.unwrap();
    assert_eq!(*calls.lock().unwrap(), ["task.toml"]);
    let Err(AppError::Usage(usage)) = run(app(), &no_config(), &["myapp", "serve", "--store", "actors.db"]).await
    else {
        panic!("a usage error")
    };
    assert!(usage.contains("unrecognized subcommand 'serve'"), "{usage}");
}

/// app, Scenario: The output flag.
#[tokio::test]
async fn a_host_command_refuses_the_output_flag() {
    let (app, calls) = run_app(Ok(()));
    let Err(AppError::Usage(usage)) = run(app, &no_config(), &["myapp", "launch", "task.toml", "-o", "json"]).await
    else {
        panic!("a usage error")
    };
    assert_eq!(usage, "launch does not take -o");
    assert!(calls.lock().unwrap().is_empty());
}

/// Requires `Bearer t1` and, when `tenant`, the header `X-Tenant: ops`; counts what it lets through.
fn guard(tenant: bool, passed: Arc<AtomicUsize>) -> impl FnOnce(Router) -> Router {
    move |app| {
        app.layer(middleware::from_fn(move |request: Request, next: Next| {
            let passed = passed.clone();
            async move {
                let headers = request.headers();
                let token = headers.get(header::AUTHORIZATION).is_some_and(|v| v == "Bearer t1");
                let tenant = !tenant || headers.get("x-tenant").is_some_and(|v| v == "ops");
                if token && tenant {
                    passed.fetch_add(1, Ordering::SeqCst);
                    next.run(request).await
                } else {
                    StatusCode::UNAUTHORIZED.into_response()
                }
            }
        }))
    }
}

/// An app whose host command `health` asks the server for its health through the context's client, after `prepare`.
fn health_app(prepare: impl FnOnce(cicada_app::CommandContext) -> cicada_app::CommandContext + Send + 'static) -> App {
    #[derive(clap::Args)]
    struct NoArgs {}
    App::new().command("health-check", "Ask the node", move |_: NoArgs, ctx| async move {
        let ctx = prepare(ctx);
        anyhow::ensure!(ctx.client(Duration::from_secs(5))?.health().await?, "unhealthy");
        Ok(())
    })
}

/// app, Scenarios of "A host command reaches the server as the operator commands do": the token, the context's
/// headers, a global flag before the command, the host's default server and no server.
#[tokio::test]
async fn a_host_command_reaches_the_server_with_the_token_and_the_headers_of_the_context() {
    let passed = Arc::new(AtomicUsize::new(0));
    let s = server_with(guard(false, passed.clone())).await;
    let mut env = no_config();
    env.insert("CICADA_TOKEN".into(), "t1".into());
    run(health_app(|ctx| ctx), &env, &["myapp", "--server", &s, "health-check"]).await.unwrap();
    run(health_app(|ctx| ctx), &env, &["myapp", "health-check", "--server", &s]).await.unwrap();
    let default = s.clone();
    run(health_app(move |ctx| ctx.default_server(default)), &env, &["myapp", "health-check"]).await.unwrap();
    assert_eq!(passed.load(Ordering::SeqCst), 3, "each call carried the token");
    let error = run(health_app(|ctx| ctx), &no_config(), &["myapp", "--server", &s, "health-check"]).await;
    assert!(error.unwrap_err().to_string().starts_with("401 "), "no token, no entry");

    let tenant = Arc::new(AtomicUsize::new(0));
    let s = server_with(guard(true, tenant.clone())).await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("config.toml");
    std::fs::write(
        &file,
        format!("[contexts.local]\nserver = \"{s}\"\ntoken = \"t1\"\nheaders = {{ \"X-Tenant\" = \"ops\" }}\n"),
    )
    .unwrap();
    let env = Env::from([("CICADA_CONFIG".to_owned(), file.display().to_string())]);
    run(health_app(|ctx| ctx), &env, &["myapp", "--context", "local", "health-check"]).await.unwrap();
    assert_eq!(tenant.load(Ordering::SeqCst), 1, "the token and the headers of the context");

    let error = run(health_app(|ctx| ctx), &no_config(), &["myapp", "health-check"]).await.unwrap_err();
    assert_eq!(error.exit_code(), 1);
    assert!(error.to_string().starts_with("no server: pass --server") && error.to_string().contains("`myapp config"));
}

/// What each request carried as `Authorization`, in order.
type Seen = Arc<std::sync::Mutex<Vec<Option<String>>>>;

/// Lets every request through and records its `Authorization`.
fn record_authorization(seen: Seen) -> impl FnOnce(Router) -> Router {
    move |app| {
        app.layer(middleware::from_fn(move |request: Request, next: Next| {
            let value = request.headers().get(header::AUTHORIZATION).map(|v| v.to_str().unwrap().to_owned());
            seen.lock().unwrap().push(value);
            next.run(request)
        }))
    }
}

/// app, Scenarios of "A host command reaches the server as the operator commands do": the host's default token, the
/// operator's token wins over it, a context with a server and no token, a context's own Authorization header and a
/// blank default token.
#[tokio::test]
async fn a_host_command_sends_the_host_s_default_token_only_when_no_other_token_is_given() {
    let seen = Seen::default();
    let s = server_with(record_authorization(seen.clone())).await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("config.toml");
    std::fs::write(
        &file,
        format!(
            "[contexts.bare]\nserver = \"{s}\"\n[contexts.own]\nserver = \"{s}\"\ntoken = \"t1\"\n\
             [contexts.basic]\nserver = \"{s}\"\nheaders = {{ \"Authorization\" = \"Basic abc\" }}\n"
        ),
    )
    .unwrap();
    let config = Env::from([("CICADA_CONFIG".to_owned(), file.display().to_string())]);
    let with = |pairs: &[(&str, &str)]| {
        let mut env = config.clone();
        env.extend(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        env
    };
    let local = |token: &'static str| health_app(move |ctx| ctx.default_token(token));
    let last = || seen.lock().unwrap().last().cloned().flatten();

    run(local("local"), &config, &["myapp", "--server", &s, "health-check"]).await.unwrap();
    assert_eq!(last().as_deref(), Some("Bearer local"), "the default token with --server");
    run(local("local"), &config, &["myapp", "--server", &s, "--token", "t1", "health-check"]).await.unwrap();
    assert_eq!(last().as_deref(), Some("Bearer t1"), "the flag wins");
    run(local("local"), &with(&[("CICADA_TOKEN", "t1")]), &["myapp", "--server", &s, "health-check"]).await.unwrap();
    assert_eq!(last().as_deref(), Some("Bearer t1"), "the variable wins");
    run(local("local"), &config, &["myapp", "--context", "own", "health-check"]).await.unwrap();
    assert_eq!(last().as_deref(), Some("Bearer t1"), "the context's token wins");
    run(local("local"), &with(&[("CICADA_CONTEXT", "bare")]), &["myapp", "health-check"]).await.unwrap();
    assert_eq!(last().as_deref(), Some("Bearer local"), "a context with a server and no token");
    run(local("local"), &config, &["myapp", "--context", "basic", "health-check"]).await.unwrap();
    assert_eq!(last().as_deref(), Some("Basic abc"), "the context's own Authorization header");
    run(local("  "), &config, &["myapp", "--server", &s, "health-check"]).await.unwrap();
    assert_eq!(last(), None, "a blank default token sends none");
    assert_eq!(seen.lock().unwrap().len(), 7);
}

/// An error of the host's own whose `source()` is `Exit(3)`.
#[derive(Debug)]
struct RunFailed(Exit);

impl std::fmt::Display for RunFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the run failed")
    }
}

impl std::error::Error for RunFailed {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

/// Runs the host command `run` that returns `error`; what `run_with` wrote to its output, and the error.
async fn run_failing(error: impl FnOnce() -> anyhow::Error + Send + 'static) -> (String, AppError) {
    let app = App::new().command("launch", "Run a task file", move |_: RunArgs, _| async move { Err(error()) });
    let out = common::Out::default();
    let line = common::args(&["myapp", "launch", "task.toml"]);
    let result = app.run_with(line, no_config(), out.clone(), std::future::pending()).await;
    (out.text(), result.unwrap_err())
}

/// app, Scenarios of "A host command chooses its exit code": through run_with, through a context, deeper in the chain
/// and code zero; and "A host command fails".
#[tokio::test]
async fn a_host_command_s_exit_gives_its_code_only_when_it_is_the_outermost_error() {
    let (out, error) = run_failing(|| Exit(3).into()).await;
    assert!(matches!(error, AppError::Failed(_)) && error.exit_code() == 3, "{error:?}");
    assert_eq!(out, "", "no error line in the output");

    let (_, error) = run_failing(|| Exit(0).into()).await;
    assert!(matches!(error, AppError::Failed(_)) && error.exit_code() == 0, "{error:?}");

    let (_, error) = run_failing(|| anyhow::Error::from(Exit(3)).context("the run failed")).await;
    assert_eq!((error.exit_code(), error.to_string()), (1, "the run failed: exit code 3".to_owned()));

    let (_, error) = run_failing(|| RunFailed(Exit(3)).into()).await;
    assert_eq!((error.exit_code(), error.to_string()), (1, "the run failed: exit code 3".to_owned()));

    let (_, error) = run_failing(|| anyhow::Error::msg(Exit(3))).await;
    assert_eq!((error.exit_code(), error.to_string()), (1, "exit code 3".to_owned()), "a message is no Exit");
}

/// app, Scenario: Other host code (a start hook of `serve`, the function of `App::tokens_with` and of
/// `App::node_config_for`).
#[tokio::test]
async fn an_exit_from_other_host_code_is_an_ordinary_error() {
    let serve = ["myapp", "serve", "--listen", "127.0.0.1:0", "--no-auth"];
    let apps: Vec<(AppOf, &[&str])> = vec![
        (Box::new(|| App::new().host(AccountActor).on_start(|_| async { Err(Exit(4).into()) })), &serve),
        (Box::new(|| App::new().host(AccountActor).node_config_for(|_| Err(Exit(4).into()))), &serve),
        (
            Box::new(|| App::new().host(AccountActor).tokens_with(|| Err(Exit(4).into()))),
            &["myapp", "serve", "--listen", "127.0.0.1:0"],
        ),
    ];
    for (app, line) in apps {
        let db = common::TempDb::new();
        let error = run(app(), &db.env(), line).await.unwrap_err();
        assert!(matches!(error, AppError::Failed(_)), "{error:?}");
        assert_eq!((error.exit_code(), error.to_string()), (1, "exit code 4".to_owned()), "{line:?}");
    }
}

/// The arguments of a host command with a flag `--server` of its own.
#[derive(Debug, clap::Args)]
struct OwnServer {
    #[arg(long)]
    server: Option<String>,
}

/// The arguments of a host command with a flag `-V` of its own.
#[derive(Debug, clap::Args)]
struct OwnVersion {
    #[arg(short = 'V')]
    verbose: bool,
}

/// The arguments of a host command with a flag `--help` of its own.
#[derive(Debug, clap::Args)]
#[command(disable_help_flag = true)]
struct OwnHelp {
    #[arg(long)]
    help: bool,
}

/// The arguments of a host command with the alias `get`.
#[derive(Debug, clap::Args)]
#[command(alias = "get")]
struct AliasGet {}

/// Builds an app again for each command line.
type AppOf = Box<dyn Fn() -> App>;

/// app, Scenarios of "A host command never shadows a built-in one", each on every command line.
#[tokio::test]
async fn a_host_command_that_shadows_a_built_in_one_fails_every_command_line() {
    let ok = |_: RunArgs, _| async { Ok(()) };
    let cases: Vec<(AppOf, &[&str])> = vec![
        (Box::new(move || App::new().host(AccountActor).command("get", "x", ok)), &["get"]),
        (Box::new(move || App::new().command("serve", "x", ok)), &["serve"]),
        (Box::new(move || App::new().host(AccountActor).command("tui", "x", ok)), &["tui"]),
        (Box::new(move || App::new().command("help", "x", ok)), &["help"]),
        (Box::new(move || App::new().command("launch", "a", ok).command("launch", "b", ok)), &["launch"]),
        (Box::new(|| App::new().command("launch", "x", |_: OwnServer, _| async { Ok(()) })), &["launch", "--server"]),
        (Box::new(|| App::new().command("launch", "x", |_: OwnVersion, _| async { Ok(()) })), &["launch", "-V"]),
        (Box::new(|| App::new().command("launch", "x", |_: OwnHelp, _| async { Ok(()) })), &["launch", "--help"]),
        (Box::new(|| App::new().command("launch", "x", |_: AliasGet, _| async { Ok(()) })), &["launch", "get"]),
    ];
    for (app, named) in cases {
        for line in
            [&["myapp", "--help"][..], &["myapp", "--version"], &["myapp", "get", "actors"], &["myapp", "serve"]]
        {
            let error = run(app(), &no_config(), line).await.unwrap_err();
            assert_eq!(error.exit_code(), 2, "{named:?} {line:?}: {error}");
            let text = error.to_string();
            assert!(named.iter().all(|n| text.contains(n)), "{named:?} {line:?}: {text}");
        }
    }
}

/// app, Scenarios: The help of a node command. Other help.
#[tokio::test]
async fn the_host_s_node_help_ends_the_help_of_the_node_commands_only() {
    const TEXT: &str = "Config: MYAPP_CONFIG names the file.";
    let app = || App::new().host(AccountActor).node_help("an earlier text").node_help(TEXT);
    for line in [
        &["myapp", "dev", "--help"][..],
        &["myapp", "serve", "--help"],
        &["myapp", "serve", "-h"],
        &["myapp", "worker", "-h"],
    ] {
        let help = run(app(), &no_config(), line).await.unwrap();
        assert!(help.trim_end().ends_with(TEXT), "{line:?}: {help}");
        assert!(!help.contains("an earlier text"), "the last call wins: {help}");
    }
    let worker = run(app(), &no_config(), &["myapp", "worker", "--help"]).await.unwrap();
    assert!(worker.contains("headers come as for the operator commands.\n\nConfig: MYAPP_CONFIG"), "{worker}");
    for line in [&["myapp", "--help"][..], &["myapp", "get", "--help"]] {
        let help = run(app(), &no_config(), line).await.unwrap();
        assert!(!help.contains(TEXT), "{line:?}: {help}");
    }
}

/// app, Scenario: Other commands (the host's directives of the log filter are not checked).
#[tokio::test]
async fn bad_log_directives_do_not_refuse_an_operator_or_host_command() {
    let s = server().await;
    let app = || App::new().host(AccountActor).log_default("myapp=loud");
    let listed = run(app(), &no_config(), &["myapp", "--server", &s, "get", "actors"]).await.unwrap();
    assert!(listed.starts_with("ADDRESS"), "{listed}");
    let (host, calls) = run_app(Ok(()));
    run(host.log_default("myapp=loud"), &no_config(), &["myapp", "launch", "task.toml"]).await.unwrap();
    assert_eq!(calls.lock().unwrap().len(), 1);
    assert!(run(app(), &no_config(), &["myapp", "serve", "--help"]).await.is_ok(), "nor the help");
}

#[derive(Serialize, Deserialize, JsonSchema)]
struct BalanceRow {
    band: String,
    balance: i64,
}

/// One row per account, at its balance, in the band `high` from 10 on.
struct Balances;

impl Projection for Balances {
    const NAME: &'static str = "balances";
    const VERSION: u32 = 1;
    const FILTERS: &'static [&'static str] = &["band"];
    type Row = BalanceRow;

    fn sources(&self) -> &[&str] {
        &["account"]
    }

    async fn rows(&self, actor: &SourceActor) -> Result<Rows<BalanceRow>, HandlerError> {
        let AccountState { balance } = serde_json::from_value(actor.state.clone())?;
        let band = if balance >= 10 { "high" } else { "low" };
        Ok(Rows::new().row("balance", balance, BalanceRow { band: band.into(), balance }))
    }
}

/// A node hosting `account` and declaring `balances`, behind `wrap`, with the accounts `b:1` to `b:5` at the balances
/// 1, 3, 10, 12 and 20; its base URL, once their rows are there.
async fn projection_server(wrap: impl FnOnce(Router) -> Router) -> String {
    let s = server_hosting(|node| node.host(AccountActor).project(Balances), wrap).await;
    for (id, balance) in [(1, 1), (2, 3), (3, 10), (4, 12), (5, 20)] {
        let state = format!("{{\"balance\":{balance}}}");
        cicada(&s, &["create", "actor", &format!("account/b:{id}"), "--state", &state]).await;
    }
    for _ in 0..200 {
        if json(&s, &["get", "rows", "balances", "--all"]).await.as_array().unwrap().len() == 5 {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the rows of balances never came");
}

/// Scenario: Rows from the command line.
#[tokio::test]
async fn the_projections_and_their_rows_are_listed_filtered_and_paged() {
    let s = projection_server(|app| app).await;
    let listed = cicada(&s, &["get", "projections"]).await;
    assert_eq!(listed.lines().next(), Some("NAME      VERSION  STATE     BEHIND  FAILING"), "{listed}");
    assert_eq!(rows(&listed)[0].split_whitespace().take(3).collect::<Vec<_>>(), ["balances", "1", "complete"]);

    let page = cicada(&s, &["get", "rows", "balances", "--filter", "band=high", "--limit", "2"]).await;
    let expected = "SOURCE       KEY      ORD  ROW\n\
                    account/b:3  balance  10   {\"band\":\"high\",\"balance\":10}\n\
                    account/b:4  balance  12   {\"band\":\"high\",\"balance\":12}\n";
    assert_eq!(page, expected);
    let all = cicada(&s, &["get", "rows", "balances", "--filter", "band=high", "--limit", "2", "--all"]).await;
    assert_eq!(rows(&all).len(), 3);
    let last = cicada(&s, &["get", "rows", "balances", "--desc", "--limit", "1"]).await;
    assert!(rows(&last)[0].starts_with("account/b:5"), "{last}");
    let items = json(&s, &["get", "rows", "balances", "--filter", "band=low"]).await;
    let source =
        serde_json::json!({"source": "account/b:1", "key": "balance", "ord": 1, "row": {"band": "low", "balance": 1}});
    assert_eq!(items.as_array().unwrap().len(), 2);
    assert_eq!(items[0], source);

    let error = cicada_fails(&s, &["get", "rows", "balances", "--filter", "colour=red"]).await;
    assert!(error.contains("declares no filter 'colour': its filters are band"), "{error}");
    let error = cicada_fails(&s, &["get", "rows", "nosuch"]).await;
    assert!(error.contains("projection nosuch not found"), "{error}");
    let usage = usage_error(&["get", "rows", "balances", "--filter", "band"]).await;
    assert!(usage.contains("--filter"), "{usage}");
    // Code review 1, note 4: a name that breaks the rule of a projection's name is a usage error.
    for bad in ["Balances", "..", "a/b", "9lives", ""] {
        let usage = usage_error(&["get", "rows", bad]).await;
        assert!(usage.contains("A projection name is 1 to 128 characters"), "{bad:?}: {usage}");
    }
}

/// Scenario: A projection no longer declared, and A projection the node declares (on the command line). `delete
/// projection` through a server that does not declare it prints the count of versions removed; one that declares it,
/// a name with no version, and a name no projection can have are refused.
#[tokio::test]
async fn delete_projection_removes_what_the_server_does_not_declare_and_prints_the_count() {
    let store = cicada::Store::memory();
    let here = server_on(store.clone(), |node| node.host(AccountActor).project(Balances), |app| app).await;
    cicada(&here, &["create", "actor", "account/b:1", "--state", "{\"balance\":3}"]).await;
    for _ in 0..200 {
        if json(&here, &["get", "rows", "balances"]).await.as_array().unwrap().len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let error = cicada_fails(&here, &["delete", "projection", "balances"]).await;
    assert!(error.contains("projection balances is declared by the server"), "{error}");

    let undeclared = ["get", "projections", "--undeclared"];
    assert!(rows(&cicada(&here, &undeclared).await).is_empty(), "the server declares it");

    let elsewhere = server_on(store, |node| node, |app| app).await;
    let listed = cicada(&elsewhere, &undeclared).await;
    assert_eq!(listed.split_whitespace().take(5).collect::<Vec<_>>(), ["NAME", "VERSIONS", "CREATED", "balances", "1"]);
    assert_eq!(json(&elsewhere, &undeclared).await[0]["versions"][0]["complete"], true);
    assert!(rows(&cicada(&elsewhere, &["get", "projections"]).await).is_empty());
    let removed = cicada(&elsewhere, &["delete", "projection", "balances"]).await;
    assert_eq!(removed, "projection balances removed: 1 version\n");
    let error = cicada_fails(&elsewhere, &["delete", "projection", "balances"]).await;
    assert!(error.contains("projection balances not found"), "{error}");
    let usage = usage_error(&["delete", "projection", "Balances"]).await;
    assert!(usage.contains("A projection name is 1 to 128 characters"), "{usage}");
}

/// A projection whose rows always fail, so its version is never complete.
struct Broken;

impl Projection for Broken {
    const NAME: &'static str = "broken";
    const VERSION: u32 = 3;
    const FILTERS: &'static [&'static str] = &[];
    type Row = BalanceRow;

    fn sources(&self) -> &[&str] {
        &["account"]
    }

    async fn rows(&self, _: &SourceActor) -> Result<Rows<BalanceRow>, HandlerError> {
        Err(HandlerError::msg("broken"))
    }
}

/// Code review 1, note 2: the binary prints the line for a version still being built on standard error, once, and the
/// table on standard output.
#[tokio::test]
async fn get_rows_says_on_stderr_that_a_version_is_still_being_built() {
    // The actor is there before the node starts, so its first scan cannot complete the version on no actors.
    let system = ActorSystem::builder(cicada::Store::memory()).host(AccountActor).project(Broken).build();
    system.initialize().await.unwrap();
    system.create(&Account { name: "x:1".into() }, &AccountState::default()).await.unwrap();
    system.start().await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a free port");
    let s = format!("http://{}", listener.local_addr().unwrap());
    let app = actor_api(system.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.expect("the server runs") });
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_cicada"))
            .args(["--server", &s, "get", "rows", "broken", "--all"])
            .env("CICADA_CONFIG", "/nonexistent/cicada/config.toml")
            .env_remove("CICADA_CONTEXT")
            .env_remove("CICADA_SERVER")
            .env_remove("CICADA_TOKEN")
            .output()
            .expect("cicada runs")
    })
    .await
    .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{stderr}");
    assert_eq!(stderr, "version 3 of broken is still being built: rows may be missing\n");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "SOURCE  KEY  ORD  ROW\n");
}

/// Scenario: Paging through a new version.
#[tokio::test]
async fn get_rows_all_fails_when_the_projection_changes_versions_between_pages() {
    // The server answers every later page as it does after a newer version completed.
    let changed = middleware::from_fn(|request: Request, next: Next| async move {
        let later = request.uri().path().starts_with("/projections/")
            && request.uri().query().is_some_and(|q| q.contains("cursor="));
        if !later {
            return next.run(request).await;
        }
        let problem = serde_json::json!({
            "type": cicada::api::problem_types::PROJECTION_VERSION_CHANGED, "title": "Projection version changed",
            "status": 409, "detail": "read again from the first page",
        });
        (StatusCode::CONFLICT, [(header::CONTENT_TYPE, cicada_axum::PROBLEM_JSON)], problem.to_string()).into_response()
    });
    let s = projection_server(|app| app.layer(changed)).await;
    assert_eq!(rows(&cicada(&s, &["get", "rows", "balances", "--limit", "2"]).await).len(), 2, "one page");
    let error = cicada_fails(&s, &["get", "rows", "balances", "--limit", "2", "--all"]).await;
    assert!(error.contains("projection balances changed versions while it was read; run the command again"), "{error}");
}
