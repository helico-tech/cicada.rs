//! The client against a real `actor_api()` server on a local port, in real time.

mod common;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::IntoResponse;
use cicada::address::TypeName;
use cicada::api::{
    BulkActorsRequest, BulkFailuresRequest, BulkRequest, BulkResponse, MessageState, problem_types as pt,
};
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada::store::{Delivery, MessageId, NodeId, OutcomeStatus, RemoveTypeResult};
use cicada::time::parse_instant;
use cicada::{
    ActorAddress, ActorApiError, ActorFilter, ActorSystem, CreateOptions, MessageFilter, OutcomesQuery, WatchTarget,
};
use cicada_axum::actor_api;
use cicada_client::{ActorClient, CancelOutcome, ClientError};
use common::*;
use serde_json::{Value, json};

fn acme() -> Account {
    account("acme", 7)
}

fn assert_problem<T: std::fmt::Debug>(result: Result<T, ClientError>, status: u16, problem_type: &str) {
    match result {
        Err(ClientError::Api(p)) => {
            assert_eq!(p.status, status, "{p:?}");
            assert_eq!(p.problem_type, problem_type, "{p:?}");
        }
        other => panic!("expected a {status} {problem_type} problem, got {other:?}"),
    }
}

fn hour() -> SendOptions {
    SendOptions::new().delay(Duration::from_secs(3600))
}

async fn balance(actors: &ActorClient, r: &Account) -> Option<i64> {
    actors.state::<_, AccountState>(r).await.unwrap().map(|s| s.balance)
}

#[tokio::test]
async fn watches_are_set_listed_and_removed() {
    let system = node_with(|b| b.host(AccountActor).host(WatcherActor)).await;
    let actors = ActorClient::new(serve(actor_api(system)).await);
    let watcher = Watcher { id: "w".into() };
    actors.create(&watcher, &NoState {}).await.unwrap();
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let (watcher, target) = (watcher.address().unwrap(), WatchTarget::Actor(acme().address().unwrap()));

    assert!(actors.watch(&target, &watcher).await.unwrap(), "new");
    assert!(!actors.watch(&WatchTarget::Actor(acme().address().unwrap()), &watcher).await.unwrap(), "set already");
    assert!(actors.watch(&WatchTarget::Every, &watcher).await.unwrap());
    let all = actors.watches(None, None, None, None).await.unwrap();
    let listed: Vec<String> = all.items.iter().map(|w| format!("{} {}", w.target, w.watcher)).collect();
    assert_eq!(listed, ["* watcher/w", "account/acme:7 watcher/w"]);
    let page = actors.watches(Some(&watcher), Some(&target), None, Some(1)).await.unwrap();
    assert_eq!((page.items.len(), page.next), (1, None));

    let account = acme().address().unwrap();
    assert_problem(actors.watch(&target, &account).await, 422, pt::NOT_A_WATCHER);
    let absent = ActorAddress::parse("watcher/nosuch").unwrap();
    assert_problem(actors.watch(&target, &absent).await, 404, pt::NO_SUCH_INSTANCE);
    assert!(actors.unwatch(&target, &watcher).await.unwrap());
    assert!(!actors.unwatch(&target, &watcher).await.unwrap(), "not stored any more");
    assert_eq!(actors.watches(None, None, None, None).await.unwrap().items.len(), 1);
}

#[tokio::test]
async fn typed_create_send_state_and_status() {
    let (actors, _, _) = client_test(|r| r).await;
    assert!(actors.create(&acme(), &owned_by("Ada")).await.unwrap().created);
    let again = actors.create(&acme(), &owned_by("Bob")).await.unwrap();
    assert!(!again.created);
    assert_eq!(again.address, acme().address().unwrap());

    let receipt = actors.send(&acme(), AccountMsg::Deposit { amount: 5 }).await.unwrap();
    assert!(!receipt.duplicate);
    assert!(receipt.deliver_at.is_some());
    eventually(async || actors.status(&receipt.id).await.unwrap().map(|s| s.status) == Some(MessageState::Done)).await;
    assert_eq!(actors.state(&acme()).await.unwrap(), Some(AccountState { balance: 5, owner: "Ada".into() }));

    let view = actors.get(&acme()).await.unwrap().unwrap();
    assert_eq!(view.address, acme().address().unwrap());
    assert_eq!(view.type_name, "account");
    assert_eq!(view.address.as_str(), "account/acme:7");
    assert_eq!(view.version, 1);

    assert!(actors.get(&account("acme", 8)).await.unwrap().is_none());
    assert!(actors.state::<_, AccountState>(&account("acme", 8)).await.unwrap().is_none());
}

#[tokio::test]
async fn the_cause_of_a_message_is_in_its_envelope() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    actors.create(&account("acme", 8), &AccountState::default()).await.unwrap();
    // The receiver is busy, so the deposit stays in its mailbox.
    let gate = MessageId::random().to_string();
    let held = actors.send(&account("acme", 8), AccountMsg::Hold { gate: gate.clone() }).await.unwrap();
    eventually(async || actors.status(&held.id).await.unwrap().unwrap().status == MessageState::Running).await;
    let receipt = actors.send(&acme(), AccountMsg::Transfer { to: 8, amount: 3 }).await.unwrap();
    eventually(async || actors.status(&receipt.id).await.unwrap().map(|s| s.status) == Some(MessageState::Done)).await;

    assert_eq!(actors.status(&receipt.id).await.unwrap().unwrap().message.caused_by, None);
    let mailbox = actors.mailbox(&account("acme", 8).address().unwrap(), None, None).await.unwrap().unwrap();
    let deposits: Vec<_> = mailbox.items.iter().filter(|m| m.message.message_type == "Deposit").collect();
    let [deposit] = deposits.as_slice() else { panic!("one deposit: {mailbox:?}") };
    assert_eq!(deposit.message.caused_by.as_ref(), Some(&receipt.id));
    assert_eq!(actors.status(&deposit.message.id).await.unwrap().unwrap().message.caused_by, Some(receipt.id.clone()));

    gates::open(&gate);
    eventually(async || balance(&actors, &account("acme", 8)).await == Some(3)).await;
}

#[tokio::test]
async fn a_typed_send_carries_its_retention_policy_served_with_the_message() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let policy = Retention {
        done: Some(Keep::last(5).unwrap()),
        failed: Some(Keep::keep_for(Duration::from_secs(30 * 24 * 3600)).unwrap()),
    };
    let receipt =
        actors.send_with(&acme(), AccountMsg::Deposit { amount: 1 }, hour().retention(policy.clone())).await.unwrap();
    assert_eq!(actors.status(&receipt.id).await.unwrap().unwrap().message.retention, Some(policy));
    let removed = actors
        .send_with(&acme(), AccountMsg::Explode, SendOptions::new().retention(Retention::REMOVE_ON_FAILED))
        .await
        .unwrap();
    actors.cancel(&receipt.id).await.unwrap();
    eventually(async || actors.status(&removed.id).await.unwrap().is_none()).await;
}

#[tokio::test]
async fn types_that_keep_no_data_and_percent_encoded_parameters() {
    let (actors, _, _) = client_test(|r| r).await;
    let odd = account("a b/c é", 1);
    assert!(actors.create(&odd, &AccountState::default()).await.unwrap().created);
    assert_eq!(actors.get(&odd).await.unwrap().unwrap().address.name(), "a b/c é:1");
    assert_eq!(actors.list_actors("account/", None, None).await.unwrap().items, [odd.address().unwrap()]);

    let beacon = Beacon { name: "b".into() };
    assert!(actors.create(&beacon, &NoState {}).await.unwrap().created);
    let blink = actors.send(&beacon, BeaconMsg::Blink).await.unwrap();
    eventually(async || actors.status(&blink.id).await.unwrap().map(|s| s.status) == Some(MessageState::Done)).await;
}

#[tokio::test]
async fn a_resend_with_the_same_id_is_reported_as_duplicate_and_enqueued_once() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let id = MessageId::random();
    let first = actors.send_with(&acme(), AccountMsg::Deposit { amount: 1 }, hour().id(id.clone())).await.unwrap();
    let second = actors.send_with(&acme(), AccountMsg::Deposit { amount: 1 }, hour().id(id)).await.unwrap();
    assert!(!first.duplicate);
    assert!(second.duplicate);
    assert_eq!(first.deliver_at, second.deliver_at);
    assert_eq!(actors.mailbox(&acme().address().unwrap(), None, None).await.unwrap().unwrap().items.len(), 1);
}

/// Server middleware that answers the first `POST` while `armed` with a broken body after the API accepted it: the
/// client sees a transport error although the send went through.
fn lose_first_ack(armed: Arc<AtomicBool>) -> impl FnOnce(Router) -> Router {
    move |router| {
        router.layer(middleware::from_fn(move |req: Request, next: Next| {
            let armed = armed.clone();
            async move {
                let lose = req.method() == Method::POST && armed.swap(false, Ordering::SeqCst);
                let response = next.run(req).await;
                if !lose {
                    return response;
                }
                let broken = futures::stream::iter([Err::<String, _>(std::io::Error::other("acknowledgement lost"))]);
                (response.status(), Body::from_stream(broken)).into_response()
            }
        }))
    }
}

#[tokio::test]
async fn a_send_whose_acknowledgement_is_lost_is_retried_with_the_same_id() {
    let armed = Arc::new(AtomicBool::new(true));
    let (actors, base, _) = client_test(lose_first_ack(armed.clone())).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let receipt = actors.send_with(&acme(), AccountMsg::Deposit { amount: 1 }, hour()).await.unwrap();
    assert!(!armed.load(Ordering::SeqCst), "the first acknowledgement was lost");
    assert!(receipt.duplicate, "the first attempt had been accepted");
    let pending = actors.mailbox(&acme().address().unwrap(), None, None).await.unwrap().unwrap();
    assert_eq!(pending.items.iter().map(|m| &m.message.id).collect::<Vec<_>>(), [&receipt.id]);

    let once = ActorClient::new(&base).send_attempts(1);
    armed.store(true, Ordering::SeqCst);
    assert!(matches!(once.send(&acme(), AccountMsg::Deposit { amount: 2 }).await, Err(ClientError::Http(_))));
}

#[tokio::test]
async fn a_503_on_send_is_retried() {
    let fail_next = Arc::new(AtomicBool::new(true));
    let flag = fail_next.clone();
    let (actors, base, _) = client_test(move |router| {
        router.layer(middleware::from_fn(move |req: Request, next: Next| {
            let flag = flag.clone();
            async move {
                if req.method() == Method::POST && flag.swap(false, Ordering::SeqCst) {
                    return StatusCode::SERVICE_UNAVAILABLE.into_response();
                }
                next.run(req).await
            }
        }))
    })
    .await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let receipt = actors.send_with(&acme(), AccountMsg::Deposit { amount: 1 }, hour()).await.unwrap();
    assert!(!receipt.duplicate);
    assert_eq!(actors.mailbox(&acme().address().unwrap(), None, None).await.unwrap().unwrap().items.len(), 1);

    fail_next.store(true, Ordering::SeqCst);
    let once = ActorClient::new(&base).send_attempts(1);
    let e = once.send(&acme(), AccountMsg::Deposit { amount: 1 }).await.unwrap_err();
    assert_eq!(e.status(), Some(503));
}

/// Longer than any wait of these tests that gets its answer.
const LONG: Duration = Duration::from_secs(30);

#[tokio::test]
async fn send_and_wait_gives_the_outcome_done_or_failed_with_its_reason() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let done = actors.send_and_wait(&acme(), AccountMsg::Deposit { amount: 5 }, LONG).await.unwrap();
    assert_eq!((done.status, done.error), (MessageState::Done, None));
    assert_eq!((done.actor, done.message.message_type.as_str()), (acme().address().unwrap(), "Deposit"));
    assert_eq!(balance(&actors, &acme()).await, Some(5));

    let failed = actors.send_and_wait(&acme(), AccountMsg::Explode, LONG).await.unwrap();
    assert_eq!((failed.status, failed.error.as_deref()), (MessageState::Failed, Some("boom")));

    let error = actors.send_and_wait(&account("acme", 8), AccountMsg::Explode, LONG).await.unwrap_err();
    assert!(matches!(error, ActorApiError::NoSuchInstance(_)), "{error:?}");
}

/// Host code waits in tasks of its own.
#[tokio::test]
async fn the_waits_run_in_a_spawned_task() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let task = tokio::spawn(async move {
        let done = actors.send_and_wait(&acme(), AccountMsg::Deposit { amount: 5 }, LONG).await?;
        assert!(actors.wait_outcome(&done.id, LONG).await?.is_some());
        actors.wait_state(&acme(), LONG, |s: AccountState| (s.balance >= 5).then_some(s.balance)).await
    });
    assert_eq!(task.await.unwrap().unwrap(), 5);
}

/// The id in a text of `send_and_wait` that says "message ID may have been accepted".
fn named_id(why: &str) -> MessageId {
    let id = why.split_once("message ").and_then(|(_, rest)| rest.strip_suffix(" may have been accepted"));
    MessageId::new(id.unwrap_or_else(|| panic!("no id in: {why}"))).unwrap()
}

/// The server takes the message and never answers the send.
#[tokio::test]
async fn send_and_wait_ends_at_its_deadline_when_the_send_gets_no_answer_and_names_the_message() {
    let (actors, _, _) = client_test(|router| {
        router.layer(middleware::from_fn(async |req: Request, next: Next| {
            let send = req.method() == Method::POST;
            let response = next.run(req).await;
            if send {
                std::future::pending::<()>().await;
            }
            response
        }))
    })
    .await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let r = acme();
    let wait = actors.send_and_wait(&r, AccountMsg::Deposit { amount: 1 }, Duration::from_millis(500));
    let error = tokio::time::timeout(LONG, wait).await.expect("the call ends").unwrap_err();
    let ActorApiError::TimedOut(why) = &error else { panic!("{error:?}") };
    assert!(why.starts_with("the send had no answer after 500ms; message "), "{why}");
    let outcome = actors.wait_outcome(&named_id(why), LONG).await.unwrap().expect("it was accepted");
    assert_eq!(outcome.status, MessageState::Done);
}

#[tokio::test]
async fn send_and_wait_on_a_closed_port_is_unavailable_and_wait_outcome_waits_for_the_node() {
    let actors = ActorClient::new("http://127.0.0.1:1").retry_delay(Duration::from_millis(10));
    let error = actors.send_and_wait(&acme(), AccountMsg::Explode, LONG).await.unwrap_err();
    let ActorApiError::Unavailable(why) = &error else { panic!("{error:?}") };
    let error = actors.wait_outcome(&named_id(why), Duration::from_millis(200)).await.unwrap_err();
    assert!(matches!(&error, ActorApiError::TimedOut(why) if why.contains("the last read failed")), "{error:?}");
}

#[tokio::test]
async fn a_delete_during_the_wait_purges_the_message() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let sent = actors.send_with(&acme(), AccountMsg::Explode, hour()).await.unwrap();
    let delete = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        actors.delete(&acme()).await.unwrap()
    };
    let (outcome, _) = tokio::join!(actors.wait_outcome(&sent.id, LONG), delete);
    assert_eq!(outcome.unwrap().expect("a record").status, MessageState::Purged);
}

#[tokio::test]
async fn wait_outcome_times_out_and_leaves_the_message_alone() {
    let (actors, base, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let id = MessageId::new("m1").unwrap();
    actors.send_with(&acme(), AccountMsg::Deposit { amount: 1 }, hour().id(id.clone())).await.unwrap();
    let error = actors.wait_outcome(&id, Duration::from_millis(200)).await.unwrap_err();
    assert_eq!(error, ActorApiError::TimedOut("message m1 had not ended after 200ms: it is pending".into()));
    assert_eq!(actors.status(&id).await.unwrap().unwrap().status, MessageState::Pending);

    actors.deliver_now(&id).await.unwrap();
    let outcome = actors.wait_outcome(&id, LONG).await.unwrap().expect("a record");
    assert_eq!((outcome.id, outcome.status), (id.clone(), MessageState::Done), "a later wait gets the end");

    let wrong = ActorClient::new(format!("{base}/nowhere")).wait_outcome(&id, LONG).await.unwrap_err();
    assert!(matches!(wrong, ActorApiError::Fatal(_)), "a wrong base URL is no missing record: {wrong:?}");
}

#[tokio::test]
async fn wait_outcome_is_none_for_a_message_whose_record_was_removed_at_its_end() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let options = SendOptions::new().retention(Retention::REMOVE_ON_DONE);
    let sent = actors.send_with(&acme(), AccountMsg::Deposit { amount: 1 }, options).await.unwrap();
    assert_eq!(actors.wait_outcome(&sent.id, LONG).await.unwrap(), None);
    assert_eq!(balance(&actors, &acme()).await, Some(1), "it ended");
    assert_eq!(actors.wait_outcome(&MessageId::random(), LONG).await.unwrap(), None, "an unknown id");
}

#[tokio::test]
async fn wait_state_returns_what_its_closure_gives_once_the_state_gets_there() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &owned_by("Ada")).await.unwrap();
    let seen = Mutex::new(Vec::new());
    let r = acme();
    let wait = actors.wait_state(&r, LONG, |s: AccountState| {
        seen.lock().unwrap().push(s.balance);
        (s.balance == 2).then_some(s.owner)
    });
    let sends = async {
        eventually(async || !seen.lock().unwrap().is_empty()).await;
        for _ in 0..2 {
            actors.send(&acme(), AccountMsg::Deposit { amount: 1 }).await.unwrap();
        }
    };
    let (got, ()) = tokio::join!(wait, sends);
    assert_eq!(got.unwrap(), "Ada");
    let seen = seen.into_inner().unwrap();
    assert_eq!((seen.first(), seen.last()), (Some(&0), Some(&2)), "read at once, then until it holds: {seen:?}");
}

#[tokio::test]
async fn wait_state_times_out_on_a_state_that_never_fits() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let never = |_: AccountState| None::<()>;
    let error = actors.wait_state(&acme(), Duration::from_millis(200), never).await.unwrap_err();
    let why = "account/acme:7 had not reached the awaited state after 200ms: the last state read did not fit";
    assert_eq!(error, ActorApiError::TimedOut(why.into()));
}

#[tokio::test]
async fn wait_state_ends_for_an_actor_that_does_not_exist_or_is_deleted_while_it_waits() {
    let (actors, _, _) = client_test(|r| r).await;
    let never = |_: AccountState| None::<()>;
    let missing = ActorApiError::NoSuchInstance("account/acme:7 does not exist".into());
    assert_eq!(actors.wait_state(&acme(), LONG, never).await.unwrap_err(), missing);

    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let reads = AtomicUsize::new(0);
    let r = acme();
    let wait = actors.wait_state(&r, LONG, |_: AccountState| {
        reads.fetch_add(1, Ordering::SeqCst);
        None::<()>
    });
    let delete = async {
        eventually(async || reads.load(Ordering::SeqCst) >= 2).await;
        assert!(actors.delete(&acme()).await.unwrap());
    };
    let (got, ()) = tokio::join!(wait, delete);
    assert_eq!(got.unwrap_err(), missing);
}

/// A scripted answer to a read of an actor.
#[derive(Debug, Clone, Copy)]
enum Reply {
    Status(u16),
    /// The API's answer, with its body broken off.
    Break,
}

/// Server middleware that counts the reads of an actor (`GET /actors/…`) and answers each with the next reply of
/// `script`, or lets the API answer when the script is empty.
fn scripted(script: Arc<Mutex<VecDeque<Reply>>>, reads: Arc<AtomicUsize>) -> impl FnOnce(Router) -> Router {
    move |router| {
        router.layer(middleware::from_fn(move |req: Request, next: Next| {
            let (script, reads) = (script.clone(), reads.clone());
            async move {
                if req.method() != Method::GET || !req.uri().path().starts_with("/actors/") {
                    return next.run(req).await;
                }
                reads.fetch_add(1, Ordering::SeqCst);
                let reply = script.lock().unwrap().pop_front();
                match reply {
                    None => next.run(req).await,
                    Some(Reply::Status(status)) => StatusCode::from_u16(status).unwrap().into_response(),
                    Some(Reply::Break) => {
                        let response = next.run(req).await;
                        let broken = futures::stream::iter([Err::<String, _>(std::io::Error::other("read lost"))]);
                        (response.status(), Body::from_stream(broken)).into_response()
                    }
                }
            }
        }))
    }
}

#[tokio::test]
async fn wait_state_ends_on_a_state_it_cannot_decode() {
    let reads = Arc::new(AtomicUsize::new(0));
    let (actors, _, _) = client_test(scripted(Arc::default(), reads.clone())).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let mut calls = 0;
    let e = actors
        .wait_state(&acme(), LONG, |_: String| {
            calls += 1;
            Some(())
        })
        .await
        .unwrap_err();
    assert!(matches!(&e, ActorApiError::Fatal(why) if why.contains("account/acme:7 cannot be read")), "{e:?}");
    assert_eq!((calls, reads.load(Ordering::SeqCst)), (0, 1));
}

#[tokio::test]
async fn wait_state_asks_again_while_the_node_is_unavailable_and_stops_at_any_other_error() {
    let unavailable = [408, 429, 502, 503, 504].map(Reply::Status);
    let script = Arc::new(Mutex::new(VecDeque::from_iter(unavailable.into_iter().chain([Reply::Break]))));
    let reads = Arc::new(AtomicUsize::new(0));
    let (actors, base, _) = client_test(scripted(script.clone(), reads.clone())).await;
    actors.create(&acme(), &owned_by("Ada")).await.unwrap();
    let got = actors.wait_state(&acme(), LONG, |s: AccountState| Some(s.owner)).await.unwrap();
    assert_eq!(got, "Ada");
    assert_eq!(reads.load(Ordering::SeqCst), 7, "five statuses and a broken body asked again");

    script.lock().unwrap().push_back(Reply::Status(500));
    let e = actors.wait_state(&acme(), LONG, |s: AccountState| Some(s.owner)).await.unwrap_err();
    assert!(matches!(&e, ActorApiError::Fatal(why) if why.contains("500")), "{e:?}");
    assert_eq!(reads.load(Ordering::SeqCst), 8, "read once");

    let not_http = ActorClient::new(base.replace("http://", "ftp://"));
    let e = not_http.wait_state(&acme(), LONG, |s: AccountState| Some(s.owner)).await.unwrap_err();
    assert!(matches!(e, ActorApiError::Invalid(_)), "{e:?}");
    assert_eq!(reads.load(Ordering::SeqCst), 8, "no request");
}

#[tokio::test]
async fn errors_carry_the_servers_problem() {
    let (actors, _, _) = client_test(|r| r).await;
    let nope = ActorAddress::parse("nope/x").unwrap();
    assert_problem(actors.create_actor(&nope, json!({})).await, 404, pt::NO_SUCH_TYPE);
    assert_problem(
        actors.create_actor(&acme().address().unwrap(), json!({"balance": "lots"})).await,
        422,
        pt::INVALID_STATE,
    );
    assert_problem(actors.create(&Beacon { name: "b".into() }, &AccountState::default()).await, 422, pt::INVALID_STATE);
    assert_problem(actors.send(&acme(), AccountMsg::Deposit { amount: 1 }).await, 404, pt::NO_SUCH_INSTANCE);
    assert_problem(actors.send_message(&nope, "Deposit", json!({}), SendOptions::new()).await, 404, pt::NO_SUCH_TYPE);

    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let address = acme().address().unwrap();
    assert_problem(
        actors.send_message(&address, "Withdraw", json!({}), SendOptions::new()).await,
        422,
        pt::UNKNOWN_MESSAGE_TYPE,
    );
    assert_problem(
        actors.send_message(&address, "Deposit", json!({"amount": "ten"}), SendOptions::new()).await,
        422,
        pt::INVALID_PAYLOAD,
    );
    let e = actors.list_actors("", None, Some(0)).await.unwrap_err();
    assert_eq!(e.status(), Some(400));
    assert_eq!(e.problem().unwrap().instance.as_deref(), Some("/actors?limit=0"));
    assert!(e.to_string().starts_with("400 Bad request: limit must be"), "{e}");
}

/// http-schema-check: the refusal of a node that does not host the type reaches the caller with its detail.
#[tokio::test]
async fn a_node_that_does_not_host_the_type_refuses_what_does_not_match_the_schema_with_its_detail() {
    let store = cicada::Store::memory();
    ActorSystem::builder(store.clone()).host(AccountActor).build().initialize().await.unwrap();
    let send_only = ActorSystem::builder(store).build();
    send_only.start().await.unwrap();
    let actors = ActorClient::new(&serve(actor_api(send_only)).await);
    let address = acme().address().unwrap();

    let refused = actors.create_actor(&address, json!({"balance": "lots"})).await.unwrap_err();
    let problem = refused.problem().expect("a problem");
    assert_eq!((problem.status, problem.problem_type.as_str()), (422, pt::INVALID_STATE));
    let detail = "State does not match the registered schema; GET /types/account has it";
    assert_eq!(problem.detail.as_deref(), Some(detail));

    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let refused = actors.send_message(&address, "Deposit", json!({"amount": "ten"}), SendOptions::new()).await;
    let problem = refused.unwrap_err().problem().cloned().expect("a problem");
    assert_eq!((problem.status, problem.problem_type.as_str()), (422, pt::INVALID_PAYLOAD));
    let detail = "Payload of 'Deposit' does not match the registered schema; GET /types/account has it";
    assert_eq!(problem.detail.as_deref(), Some(detail));
}

#[tokio::test]
async fn delivery_times_correlation_id_and_headers() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let far = parse_instant("2999-01-01T00:00:00Z").unwrap();
    let at_receipt = actors
        .send_with(
            &acme(),
            AccountMsg::Deposit { amount: 3 },
            SendOptions::new().at(far).correlation_id("corr").header("trace", "t1"),
        )
        .await
        .unwrap();
    assert_eq!(at_receipt.deliver_at, Some(far));
    let raw = actors
        .send_message(
            &acme().address().unwrap(),
            "Deposit",
            json!({"amount": 2}),
            SendOptions { delivery: Delivery::After(Duration::from_secs(3600)), ..SendOptions::new() },
        )
        .await
        .unwrap();
    let delayed = actors
        .send_with(&acme(), AccountMsg::Deposit { amount: 1 }, SendOptions::new().delay(Duration::from_secs(7200)))
        .await
        .unwrap();
    assert!(delayed.deliver_at.unwrap() > raw.deliver_at.unwrap());

    let address = acme().address().unwrap();
    let page = actors.mailbox(&address, None, Some(2)).await.unwrap().unwrap();
    assert_eq!(page.items.iter().map(|m| &m.message.id).collect::<Vec<_>>(), [&raw.id, &delayed.id]);
    let rest = actors.mailbox(&address, page.next.as_deref(), None).await.unwrap().unwrap();
    let [last] = rest.items.as_slice() else { panic!("one more message: {rest:?}") };
    assert_eq!(last.message.correlation_id.as_deref(), Some("corr"));
    assert_eq!(last.message.headers, [("trace".to_owned(), "t1".to_owned())].into());
    assert_eq!(last.message.message_type, "Deposit");
    assert!(actors.mailbox(&account("acme", 99).address().unwrap(), None, None).await.unwrap().is_none());

    // Across instances: by URI, each mailbox in delivery order; the cursor carries over.
    actors.create(&account("other", 1), &AccountState::default()).await.unwrap();
    let other = actors.send_with(&account("other", 1), AccountMsg::Deposit { amount: 4 }, hour()).await.unwrap();
    let across = actors.list_pending("account/", None, Some(2)).await.unwrap();
    assert_eq!(across.items.iter().map(|m| &m.id).collect::<Vec<_>>(), [&raw.id, &delayed.id]);
    let next = actors.list_pending("account/", across.next.as_deref(), None).await.unwrap();
    assert_eq!(next.items.iter().map(|m| &m.id).collect::<Vec<_>>(), [&at_receipt.id, &other.id]);
}

#[tokio::test]
async fn cancel_outcomes() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let later = actors.send_with(&acme(), AccountMsg::Deposit { amount: 1 }, hour()).await.unwrap();
    assert_eq!(actors.cancel(&later.id).await.unwrap(), CancelOutcome::Cancelled);
    assert_eq!(actors.status(&later.id).await.unwrap().unwrap().status, MessageState::Cancelled);
    assert_eq!(actors.cancel(&later.id).await.unwrap(), CancelOutcome::AlreadyFinished);
    assert_eq!(actors.cancel(&MessageId::random()).await.unwrap(), CancelOutcome::NotFound);
    assert!(actors.status(&MessageId::random()).await.unwrap().is_none());

    let gate = MessageId::random().to_string();
    let held = actors.send(&acme(), AccountMsg::Hold { gate: gate.clone() }).await.unwrap();
    eventually(async || actors.status(&held.id).await.unwrap().unwrap().status == MessageState::Running).await;
    assert!(actors.status(&held.id).await.unwrap().unwrap().node.is_some());
    assert_eq!(actors.cancel(&held.id).await.unwrap(), CancelOutcome::Running);
    gates::open(&gate);
    eventually(async || actors.status(&held.id).await.unwrap().unwrap().status == MessageState::Done).await;
}

#[tokio::test]
async fn delete_purges_and_list_pages() {
    let (actors, _, _) = client_test(|r| r).await;
    for i in 1..=3 {
        actors.create(&account("acme", i), &AccountState::default()).await.unwrap();
    }
    actors.create(&account("other", 1), &AccountState::default()).await.unwrap();
    let pending = actors.send_with(&account("acme", 1), AccountMsg::Deposit { amount: 1 }, hour()).await.unwrap();

    let first = actors.list_actors("account/acme:", None, Some(2)).await.unwrap();
    assert_eq!(first.items, [account("acme", 1).address().unwrap(), account("acme", 2).address().unwrap()]);
    let second = actors.list_actors("account/acme:", first.next.as_deref(), Some(2)).await.unwrap();
    assert_eq!(second.items, [account("acme", 3).address().unwrap()]);
    assert!(second.next.is_none());
    assert_eq!(actors.list_actors("", None, None).await.unwrap().items.len(), 4);

    assert!(actors.delete(&account("acme", 1)).await.unwrap());
    assert!(!actors.delete(&account("acme", 1)).await.unwrap());
    assert_eq!(actors.status(&pending.id).await.unwrap().unwrap().status, MessageState::Purged);
}

/// Scenarios: A page holds complete stored snapshots; Pages have the same boundaries as address-only pages.
#[tokio::test]
async fn actors_are_listed_with_their_state_in_the_pages_of_the_address_listing() {
    let (actors, _, _) = client_test(|r| r).await;
    for i in 1..=3 {
        actors.create(&account("acme", i), &AccountState::default()).await.unwrap();
    }
    actors.create(&account("other", 1), &AccountState::default()).await.unwrap();
    actors.send(&account("acme", 2), AccountMsg::Deposit { amount: 5 }).await.unwrap();
    eventually(async || balance(&actors, &account("acme", 2)).await == Some(5)).await;
    assert!(actors.pause_mailbox(&account("acme", 3).address().unwrap()).await.unwrap());

    let first = actors.list_actors_with_state("account/acme:", None, Some(2)).await.unwrap();
    let addresses = actors.list_actors("account/acme:", None, Some(2)).await.unwrap();
    assert_eq!(first.items.iter().map(|v| v.address.clone()).collect::<Vec<_>>(), addresses.items);
    assert_eq!(first.next, addresses.next);
    let second = actors.list_actors_with_state("account/acme:", first.next.as_deref(), Some(2)).await.unwrap();
    assert_eq!(second.items.len(), 1);
    assert!(second.next.is_none());
    for view in first.items.iter().chain(&second.items) {
        assert_eq!(Some(view), actors.get_actor(&view.address).await.unwrap().as_ref());
    }
    let [_, deposited] = &first.items[..] else { panic!("two views") };
    assert_eq!(
        (deposited.state["balance"].clone(), deposited.version, deposited.type_name.as_str()),
        (json!(5), 1, "account")
    );
    assert!(second.items[0].paused);
    assert_eq!(actors.list_actors_with_state("", None, None).await.unwrap().items.len(), 4);
    assert!(actors.list_actors_with_state("nobody/", None, None).await.unwrap().items.is_empty());
    let e = actors.list_actors_with_state("", None, Some(0)).await.unwrap_err();
    assert_eq!(e.status(), Some(400));
}

/// management-api, Scenario: Before and after the first turn. `get_actor` and `list_actors_with_state` return the time
/// of the last turn: none before the first, then the time of its commit, the `finished_at` of its outcome.
#[tokio::test]
async fn get_actor_and_the_state_listing_return_the_time_of_the_last_turn() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let address = acme().address().unwrap();
    assert_eq!(actors.get_actor(&address).await.unwrap().expect("there").last_turn_at, None, "no turn yet");
    let listed = actors.list_actors_with_state("account/", None, None).await.unwrap();
    assert_eq!(listed.items[0].last_turn_at, None);

    let receipt = actors.send(&acme(), AccountMsg::Deposit { amount: 5 }).await.unwrap();
    eventually(async || actors.status(&receipt.id).await.unwrap().map(|s| s.status) == Some(MessageState::Done)).await;
    let finished = actors.status(&receipt.id).await.unwrap().expect("known").finished_at;
    assert!(finished.is_some());
    assert_eq!(actors.get_actor(&address).await.unwrap().expect("there").last_turn_at, finished);
    let listed = actors.list_actors_with_state("account/", None, None).await.unwrap();
    assert_eq!(listed.items[0].last_turn_at, finished);
}

/// Scenarios: Filter across types; Every label must match; A value may hold an equals sign. Both listings send each
/// label as `label=name=value`, percent-encoded, and keep taking a prefix; the server refuses a bad label (`400`).
#[tokio::test]
async fn both_listings_send_a_label_filter_and_the_server_refuses_a_bad_one() {
    let (actors, _, _) = client_test(|r| r).await;
    let labelled = |pairs: &[(&str, &str)]| pairs.iter().fold(CreateOptions::new(), |o, (n, v)| o.label(*n, *v));
    let state = AccountState::default();
    actors
        .create_with(&account("acme", 1), &state, labelled(&[("repo", "monorepo"), ("expr", "a=b&c")]))
        .await
        .unwrap();
    actors.create_with(&account("acme", 2), &state, labelled(&[("repo", "monorepo")])).await.unwrap();
    actors.create_with(&account("other", 1), &state, labelled(&[("repo", "monorepo")])).await.unwrap();
    actors.create(&account("acme", 3), &state).await.unwrap();

    let repo = ActorFilter::new().label("repo", "monorepo");
    let all = actors.list_actors(repo.clone(), None, None).await.unwrap().items;
    assert_eq!(all, [account("acme", 1), account("acme", 2), account("other", 1)].map(|a| a.address().unwrap()));
    let acme = ActorFilter::prefix("account/acme:").label("repo", "monorepo");
    let first = actors.list_actors_with_state(acme.clone(), None, Some(1)).await.unwrap();
    assert_eq!(first.items[0].labels["repo"], "monorepo");
    let second = actors.list_actors_with_state(acme, first.next.as_deref(), Some(1)).await.unwrap();
    assert_eq!(second.items[0].address, account("acme", 2).address().unwrap());
    assert!(second.next.is_none());
    let both = repo.clone().label("expr", "a=b&c");
    assert_eq!(
        actors.list_actors(both.clone(), None, None).await.unwrap().items,
        [account("acme", 1).address().unwrap()]
    );
    assert_eq!(actors.list_actors_with_state(both, None, None).await.unwrap().items.len(), 1);
    assert_eq!(
        actors.list_actors("account/acme:", None, None).await.unwrap().items.len(),
        3,
        "a prefix lists as before"
    );

    for bad in [ActorFilter::new().label("Repo", "x"), ActorFilter::new().label("repo", "")] {
        assert_problem(actors.list_actors(bad.clone(), None, None).await, 400, pt::BAD_REQUEST);
        assert_problem(actors.list_actors_with_state(bad, None, None).await, 400, pt::BAD_REQUEST);
    }
}

/// Scenarios: An older server ignores the filter; A listing without labels. A server that answers `200` without
/// `Cicada-Label-Filter: applied` (one before 0.34.0 ignores `label`) makes a filtered listing an error that says so;
/// a listing without labels does not look for the header.
#[tokio::test]
async fn a_filtered_listing_fails_when_the_server_did_not_apply_the_filter_and_one_without_labels_does_not() {
    let older = |router: Router| {
        router.layer(middleware::from_fn(|req: Request, next: Next| async move {
            let mut response = next.run(req).await;
            response.headers_mut().remove(cicada::api::LABEL_FILTER_HEADER);
            response
        }))
    };
    let (actors, _, _) = client_test(older).await;
    let options = CreateOptions::new().label("repo", "monorepo");
    actors.create_with(&acme(), &AccountState::default(), options).await.unwrap();

    let repo = ActorFilter::new().label("repo", "monorepo");
    for e in [
        actors.list_actors(repo.clone(), None, None).await.unwrap_err(),
        actors.list_actors_with_state(repo, None, None).await.unwrap_err(),
    ] {
        assert!(matches!(e, ClientError::Body(_)), "{e:?}");
        assert!(e.to_string().contains("the server ignored the label filter"), "{e}");
    }
    assert_eq!(actors.list_actors("", None, None).await.unwrap().items, [acme().address().unwrap()]);
    assert_eq!(actors.list_actors_with_state(ActorFilter::new(), None, None).await.unwrap().items.len(), 1);
}

/// The paused actors, or the others, and an error when the server did not say that it applied the filter.
#[tokio::test]
async fn the_listings_filter_by_paused_and_fail_when_the_server_did_not_apply_it() {
    let (actors, _, _) = client_test(|r| r).await;
    let other = account("other", 1);
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    actors.create(&other, &AccountState::default()).await.unwrap();
    actors.pause_mailbox(&acme().address().unwrap()).await.unwrap();
    let paused = ActorFilter::new().paused(true);
    assert_eq!(actors.list_actors(paused.clone(), None, None).await.unwrap().items, [acme().address().unwrap()]);
    let running = actors.list_actors_with_state(ActorFilter::new().paused(false), None, None).await.unwrap();
    assert_eq!(running.items.iter().map(|a| &a.address).collect::<Vec<_>>(), [&other.address().unwrap()]);

    let older = |router: Router| {
        router.layer(middleware::from_fn(|req: Request, next: Next| async move {
            let mut response = next.run(req).await;
            response.headers_mut().remove(cicada::api::PAUSED_FILTER_HEADER);
            response
        }))
    };
    let (actors, _, _) = client_test(older).await;
    for filter in [paused, ActorFilter::new().paused(false)] {
        let e = actors.list_actors(filter, None, None).await.unwrap_err();
        assert!(matches!(e, ClientError::Body(_)), "{e:?}");
        assert!(e.to_string().contains("the server ignored"), "{e}");
    }
    assert!(actors.list_actors("", None, None).await.unwrap().items.is_empty(), "without the filter, no error");
}

/// Scenario: The generated contract and client describe the new route. Against a server without `GET /actors/states`
/// (one before 0.16.9), the method returns that server's error after one request and reads no actor one by one.
#[tokio::test]
async fn the_state_listing_against_an_older_server_returns_its_error_and_does_not_fall_back() {
    let paths = Arc::new(Mutex::new(Vec::new()));
    let seen = paths.clone();
    let older = move |router: Router| {
        router.layer(middleware::from_fn(move |req: Request, next: Next| {
            let seen = seen.clone();
            async move {
                seen.lock().unwrap().push(req.uri().path().to_owned());
                if req.uri().path() == "/actors/states" {
                    return StatusCode::NOT_FOUND.into_response();
                }
                next.run(req).await
            }
        }))
    };
    let (actors, _, _) = client_test(older).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    paths.lock().unwrap().clear();
    let e = actors.list_actors_with_state("", None, None).await.unwrap_err();
    assert_eq!(e.status(), Some(404));
    assert_eq!(*paths.lock().unwrap(), ["/actors/states"]);
}

#[tokio::test]
async fn the_children_of_an_actor_are_listed_its_children_name_it_and_a_delete_removes_them() {
    let (actors, _, _) = client_test(|r| r).await;
    let parent = account("acme", 1);
    let address = parent.address().unwrap();
    actors.create(&parent, &AccountState::default()).await.unwrap();
    for id in [3, 2] {
        actors.send(&parent, AccountMsg::Open { id }).await.unwrap();
    }
    eventually(async || actors.children(&address, None, None).await.unwrap().unwrap().items.len() == 2).await;

    let first = actors.children(&address, None, Some(1)).await.unwrap().expect("the parent exists");
    assert_eq!(first.items, [account("acme", 2).address().unwrap()]);
    let second = actors.children(&address, first.next.as_deref(), Some(1)).await.unwrap().unwrap();
    assert_eq!(second.items, [account("acme", 3).address().unwrap()]);
    assert!(second.next.is_none());
    assert_eq!(actors.get(&account("acme", 2)).await.unwrap().unwrap().parent, Some(address.clone()));
    assert_eq!(actors.get(&parent).await.unwrap().unwrap().parent, None);
    assert_eq!(actors.children(&account("nobody", 1).address().unwrap(), None, None).await.unwrap(), None);

    assert!(actors.delete(&parent).await.unwrap());
    assert_eq!(actors.get(&account("acme", 2)).await.unwrap(), None, "the delete removed the children too");
}

#[tokio::test]
async fn send_bodies_leave_out_absent_optional_fields_so_nodes_that_do_not_know_them_yet_accept_them() {
    // A node of an older version decodes request bodies strictly (unknown keys are 400), so a body must not carry
    // "retry": null, or any other absent field, when the caller did not set it.
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = bodies.clone();
    let (actors, _, _) = client_test(move |router| {
        router.layer(middleware::from_fn(move |req: Request, next: Next| {
            let recorded = recorded.clone();
            async move {
                let (parts, body) = req.into_parts();
                let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
                recorded.lock().unwrap().push(String::from_utf8(bytes.to_vec()).unwrap());
                next.run(Request::from_parts(parts, Body::from(bytes))).await
            }
        }))
    })
    .await;
    let last = || bodies.lock().unwrap().last().cloned().unwrap();
    let keys = |body: &str| {
        serde_json::from_str::<Value>(body).unwrap().as_object().unwrap().keys().cloned().collect::<Vec<_>>()
    };
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    actors.send(&acme(), AccountMsg::Deposit { amount: 1 }).await.unwrap();
    assert_eq!(keys(&last()), ["id", "type", "payload", "headers"], "{}", last());
    assert!(!last().contains("null"), "{}", last());

    let retry = RetryPolicy::new(2, Backoff::fixed(Duration::from_secs(3600)).unwrap()).unwrap();
    actors
        .send_with(&acme(), AccountMsg::Deposit { amount: 2 }, hour().correlation_id("c").retry(retry))
        .await
        .unwrap();
    assert_eq!(keys(&last()), ["id", "type", "payload", "delay", "correlationId", "headers", "retry"]);
    // Null values inside the payload are data and stay.
    actors
        .send_message(&acme().address().unwrap(), "Deposit", json!({"amount": 3, "note": null}), SendOptions::new())
        .await
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&last()).unwrap()["payload"]["note"], Value::Null);
    // A create of a type that keeps no data sends its empty state.
    actors.create(&Beacon { name: "x".into() }, &NoState {}).await.unwrap();
    assert_eq!(last(), r#"{"state":{}}"#);
}

/// One actor is listed by its address, without the actors of longer addresses.
#[tokio::test]
async fn outcomes_of_one_actor() {
    let (actors, _, _) = client_test(|r| r).await;
    let (own, longer) = (account("acme", 7), account("acme", 71));
    let mut sent = Vec::new();
    for to in [&own, &longer, &own] {
        actors.create(to, &AccountState::default()).await.unwrap();
        let id = actors.send(to, AccountMsg::Deposit { amount: 1 }).await.unwrap().id;
        eventually(async || actors.outcomes(&OutcomesQuery::new()).await.unwrap().items.iter().any(|o| o.id == id))
            .await;
        sent.push(id);
    }
    let address = own.address().unwrap();
    let by_prefix = actors.outcomes(&OutcomesQuery::new().prefix(address.as_str())).await.unwrap();
    assert_eq!(by_prefix.items.len(), 3, "a prefix matches the longer address too");

    let query = OutcomesQuery::new().address(&address);
    let oldest = actors.outcomes(&query).await.unwrap();
    assert_eq!(oldest.items.iter().map(|o| &o.id).collect::<Vec<_>>(), [&sent[0], &sent[2]]);
    let query = query.newest_first().limit(1);
    let newest = actors.outcomes(&query).await.unwrap();
    assert_eq!(newest.items[0].id, sent[2]);
    let before = actors.outcomes(&query.clone().after(newest.next.unwrap())).await.unwrap();
    assert_eq!((&before.items[0].id, before.next), (&sent[0], None));

    assert_problem(actors.outcomes(&query.prefix("account/")).await, 400, pt::BAD_REQUEST);
}

/// The filters of the outcomes and of the pending messages, and the marks and the turn of an outcome.
#[tokio::test]
async fn outcomes_and_messages_by_their_filters() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let request = || SendOptions::new().correlation_id("req 1/ü");
    let boom = actors.send_with(&acme(), AccountMsg::Explode, request()).await.unwrap().id;
    let deposit = actors.send_with(&acme(), AccountMsg::Deposit { amount: 1 }, request()).await.unwrap().id;
    let done = actors.wait_outcome(&deposit, Duration::from_secs(10)).await.unwrap().unwrap();
    let node = NodeId::new(done.node.expect("the node that ran it")).unwrap();
    assert!(done.started_at.unwrap() <= done.finished_at);

    let all = OutcomesQuery::new;
    let failed = || all().status(OutcomeStatus::Failed);
    let ids = async |query: OutcomesQuery| {
        let page = actors.outcomes(&query).await.unwrap();
        page.items.into_iter().map(|o| o.id).collect::<Vec<_>>()
    };
    assert_eq!(ids(all().message_type("Explode")).await, std::slice::from_ref(&boom));
    assert_eq!(ids(all().correlation_id("req 1/ü")).await, [boom.clone(), deposit.clone()]);
    assert_eq!(ids(all().error_contains("boom")).await, std::slice::from_ref(&boom));
    assert_eq!(ids(all().node(&node)).await, [boom.clone(), deposit]);
    assert!(ids(all().until(parse_instant("2020-01-01T00:00:00Z").unwrap())).await.is_empty());
    assert_eq!(ids(failed().handled(false)).await, std::slice::from_ref(&boom));
    assert_problem(actors.outcomes(&all().error_contains("")).await, 400, pt::BAD_REQUEST);

    actors.pause_mailbox(&acme().address().unwrap()).await.unwrap();
    let copy = actors.retry(&boom).await.unwrap().unwrap().id;
    assert!(ids(failed().handled(false)).await.is_empty(), "the retry handled it");
    let handled = actors.outcomes(&failed().handled(true)).await.unwrap().items.remove(0);
    assert_eq!((handled.id, handled.retried_by, handled.dismissed_at), (boom, Some(copy.clone()), None));

    let pending = async |filter: MessageFilter| {
        let page = actors.list_pending(filter, None, None).await.unwrap();
        page.items.into_iter().map(|m| m.id).collect::<Vec<_>>()
    };
    let messages = MessageFilter::new;
    assert_eq!(
        pending(messages().message_type("Explode").correlation_id("req 1/ü")).await,
        std::slice::from_ref(&copy)
    );
    assert!(pending(messages().message_type("Deposit")).await.is_empty());
    assert!(pending(messages().overdue()).await.is_empty(), "the actor is paused");
}

/// A server before 0.42.0 ignores the filters it does not know: an item that they leave out is an error.
#[tokio::test]
async fn a_filter_that_the_server_ignored_is_an_error() {
    let older = |router: Router| {
        router.layer(middleware::from_fn(|mut req: Request, next: Next| async move {
            if let path @ ("/outcomes" | "/messages") = req.uri().path() {
                *req.uri_mut() = path.parse().unwrap();
            }
            next.run(req).await
        }))
    };
    let (actors, _, _) = client_test(older).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let boom = actors.send(&acme(), AccountMsg::Explode).await.unwrap().id;
    actors.wait_outcome(&boom, Duration::from_secs(10)).await.unwrap();
    actors.send_with(&acme(), AccountMsg::Deposit { amount: 1 }, hour()).await.unwrap();
    let all = OutcomesQuery::new;
    for query in [
        all().message_type("Deposit"),
        all().correlation_id("c"),
        all().error_contains("bang"),
        all().node(&NodeId::new("nobody").unwrap()),
        all().until(parse_instant("2020-01-01T00:00:00Z").unwrap()),
        all().handled(true),
    ] {
        let e = actors.outcomes(&query).await.unwrap_err();
        assert!(e.to_string().contains("the server ignored a filter"), "{query:?}: {e}");
    }
    let one = actors.list_pending(MessageFilter::new().overdue(), None, None).await.unwrap().items;
    assert_eq!(one.len(), 1, "one message can be a page of overdue ones");
    // Each has one message, in the order of the actors and not of the time; then one of them has two.
    let far = SendOptions::new().delay(Duration::from_secs(7200));
    actors.create(&account("a", 1), &AccountState::default()).await.unwrap();
    actors.send_with(&account("a", 1), AccountMsg::Deposit { amount: 1 }, far).await.unwrap();
    let messages = MessageFilter::new;
    let ignored = async |filter: MessageFilter| {
        let e = actors.list_pending(filter, None, None).await.unwrap_err();
        assert!(e.to_string().contains("the server ignored a filter"), "{e}");
    };
    ignored(messages().message_type("Explode")).await;
    ignored(messages().correlation_id("c")).await;
    ignored(messages().overdue()).await;
    actors.send_with(&acme(), AccountMsg::Deposit { amount: 1 }, hour()).await.unwrap();
    ignored(messages().overdue()).await;
}

/// The outcomes of a server before 0.42.0 have no marks, so each of them would pass as one that nobody handled.
#[tokio::test]
async fn an_outcome_without_marks_is_no_answer_to_handled() {
    let older = |router: Router| {
        router.layer(middleware::from_fn(|req: Request, next: Next| async move {
            let outcomes = req.uri().path() == "/outcomes";
            let answer = next.run(req).await;
            if !outcomes {
                return answer;
            }
            let body = axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap();
            let mut page: serde_json::Value = serde_json::from_slice(&body).unwrap();
            for item in page["items"].as_array_mut().unwrap() {
                item.as_object_mut().unwrap().retain(|key, _| key != "retriedBy" && key != "dismissedAt");
            }
            axum::Json(page).into_response()
        }))
    };
    let (actors, _, _) = client_test(older).await;
    let open = OutcomesQuery::new().status(OutcomeStatus::Failed).handled(false);
    assert!(actors.outcomes(&open).await.unwrap().items.is_empty(), "nothing shows it");
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let boom = actors.send(&acme(), AccountMsg::Explode).await.unwrap().id;
    actors.wait_outcome(&boom, Duration::from_secs(10)).await.unwrap();
    assert_eq!(actors.outcomes(&OutcomesQuery::new()).await.unwrap().items.len(), 1);
    let e = actors.outcomes(&open).await.unwrap_err();
    assert!(e.to_string().contains("the server ignored a filter"), "{e}");
}

/// A server before 0.41.0 does not know `address` and lists every actor: that is an error and not an answer.
#[tokio::test]
async fn outcomes_of_one_actor_fail_when_the_server_ignored_the_address() {
    let older = |router: Router| {
        router.layer(middleware::from_fn(|mut req: Request, next: Next| async move {
            if req.uri().path() == "/outcomes" {
                *req.uri_mut() = "/outcomes".parse().unwrap();
            }
            next.run(req).await
        }))
    };
    let (actors, _, _) = client_test(older).await;
    actors.create(&account("other", 1), &AccountState::default()).await.unwrap();
    actors.send(&account("other", 1), AccountMsg::Explode).await.unwrap();
    eventually(async || !actors.outcomes(&OutcomesQuery::new()).await.unwrap().items.is_empty()).await;

    let e = actors.outcomes(&OutcomesQuery::new().address(&acme().address().unwrap())).await.unwrap_err();
    assert!(matches!(e, ClientError::Body(_)), "{e:?}");
    assert!(e.to_string().contains("the server ignored the address"), "{e}");
}

#[tokio::test]
async fn outcomes_and_types() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    actors.create(&account("other", 1), &AccountState::default()).await.unwrap();
    let boom = actors.send(&acme(), AccountMsg::Explode).await.unwrap();
    actors.send(&account("other", 1), AccountMsg::Explode).await.unwrap();
    eventually(async || {
        actors.outcomes(&OutcomesQuery::new().status(OutcomeStatus::Failed)).await.unwrap().items.len() == 2
    })
    .await;

    let mine =
        actors.outcomes(&OutcomesQuery::new().prefix("account/acme:").status(OutcomeStatus::Failed)).await.unwrap();
    let [mine] = mine.items.as_slice() else { panic!("one failure: {mine:?}") };
    assert_eq!(mine.id, boom.id);
    assert_eq!(mine.status, MessageState::Failed);
    assert!(mine.error.as_deref().unwrap().contains("boom"));
    assert_eq!(mine.message.message_type, "Explode");
    let far = parse_instant("2999-01-01T00:00:00Z").unwrap();
    assert!(
        actors.outcomes(&OutcomesQuery::new().status(OutcomeStatus::Failed).since(far)).await.unwrap().items.is_empty()
    );
    assert_eq!(
        actors.outcomes(&OutcomesQuery::new().status(OutcomeStatus::Failed).limit(1)).await.unwrap().items.len(),
        1
    );

    // A finished message of another status shows with `status=done` and without a status, not under `failed`.
    let deposit = actors.send(&acme(), AccountMsg::Deposit { amount: 1 }).await.unwrap();
    eventually(async || {
        let done =
            actors.outcomes(&OutcomesQuery::new().prefix("account/acme:").status(OutcomeStatus::Done)).await.unwrap();
        done.items.iter().any(|o| o.id == deposit.id)
    })
    .await;
    let newest = actors.outcomes(&OutcomesQuery::new().prefix("account/acme:").newest_first().limit(1)).await.unwrap();
    assert_eq!(newest.items[0].id, deposit.id);
    let before = actors
        .outcomes(&OutcomesQuery::new().prefix("account/acme:").newest_first().after(newest.next.unwrap()))
        .await
        .unwrap();
    assert_eq!((before.items.len(), &before.items[0].id, before.next), (1, &boom.id, None));
    let everything = actors.outcomes(&OutcomesQuery::new()).await.unwrap();
    assert!(everything.items.iter().any(|o| o.id == deposit.id) && everything.items.iter().any(|o| o.id == boom.id));
    assert_eq!(actors.outcomes(&OutcomesQuery::new().status(OutcomeStatus::Failed)).await.unwrap().items.len(), 2);

    let types = actors.types().await.unwrap();
    assert_eq!(types.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["account", "beacon"]);
    assert_eq!(
        types[0].messages.keys().map(String::as_str).collect::<Vec<_>>(),
        ["Deposit", "Explode", "Hold", "Open", "Transfer"]
    );
    assert_eq!(types[1].state["type"], "object");
}

#[tokio::test]
async fn caused_by_lists_what_a_message_sent() {
    let (actors, _, _) = client_test(|r| r).await;
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    actors.create(&account("acme", 2), &AccountState::default()).await.unwrap();
    let transfer = actors.send(&acme(), AccountMsg::Transfer { to: 2, amount: 3 }).await.unwrap();
    let caused = async || actors.caused_by(&transfer.id, None, None).await.unwrap().unwrap();
    eventually(async || {
        caused().await.items.iter().all(|c| c.status == MessageState::Done) && !caused().await.items.is_empty()
    })
    .await;

    let page = caused().await;
    let [deposit] = page.items.as_slice() else { panic!("one caused message: {page:?}") };
    assert_eq!(deposit.message.message_type, "Deposit");
    assert_eq!(deposit.message.caused_by, Some(transfer.id.clone()));
    assert_eq!(page.next, None);
    assert!(actors.caused_by(&deposit.id, None, Some(5)).await.unwrap().unwrap().items.is_empty());
    assert!(actors.caused_by(&MessageId::random(), None, None).await.unwrap().is_none());
}

#[tokio::test]
async fn stats_count_what_is_stored() {
    let (actors, _, _) = client_test(|r| r).await;
    let none = actors.stats("").await.unwrap();
    assert_eq!((none.actors, none.pending, none.oldest_due), (0, 0, None));
    assert_eq!((none.failed, none.types.len()), (0, 0));
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    actors.create(&account("other", 1), &AccountState::default()).await.unwrap();
    actors.send_with(&acme(), AccountMsg::Deposit { amount: 1 }, hour()).await.unwrap();
    let all = actors.stats("").await.unwrap();
    assert_eq!((all.actors, all.pending, all.oldest_due), (2, 1, None), "the message is delayed");
    let mine = actors.stats("account/acme:").await.unwrap();
    assert_eq!((mine.actors, mine.pending), (1, 1));
    assert!(actors.pause_mailbox(&acme().address().unwrap()).await.unwrap());
    let paused = actors.stats("").await.unwrap();
    let [of_account] = paused.types.as_slice() else { panic!("one type: {paused:?}") };
    assert_eq!((of_account.type_name.as_str(), of_account.actors, of_account.paused), ("account", 2, 1));
    assert_eq!((of_account.running, of_account.due, of_account.failed, of_account.open_failed), (0, 0, 0, 0));
    assert_eq!(actors.stats("beacon/").await.unwrap().actors, 0);
}

#[tokio::test]
async fn stats_of_an_older_server_without_the_counts_per_type_are_an_error() {
    let app = Router::new().route(
        "/stats",
        axum::routing::get(|| async { axum::Json(json!({"actors": 3, "pending": 1, "oldestDue": null})) }),
    );
    let actors = ActorClient::new(serve(app).await);
    let error = actors.stats("").await.unwrap_err();
    assert!(matches!(error, ClientError::Body(_)), "not counts of zero: {error:?}");
}

#[tokio::test]
async fn many_actors_are_paused_resumed_and_deleted_in_one_call() {
    let (actors, _, _) = client_test(|r| r).await;
    for (tenant, id) in [("acme", 1), ("acme", 2), ("bolt", 1)] {
        let options = CreateOptions::new().label("tenant", tenant);
        actors.create_with(&account(tenant, id), &AccountState::default(), options).await.unwrap();
    }
    let did = |r: BulkResponse| (r.affected, r.more);
    let acme = BulkActorsRequest::prefix("account/").label("tenant", "acme");
    assert_eq!(did(actors.bulk_pause_actors(&acme).await.unwrap()), (2, false));
    let one = BulkActorsRequest::addresses([account("acme", 1).address().unwrap()]);
    assert_eq!(did(actors.bulk_resume_actors(&one).await.unwrap()), (1, false));
    assert!(actors.get(&account("acme", 2)).await.unwrap().unwrap().paused);
    let labelled = BulkActorsRequest::default().label("tenant", "acme");
    assert_eq!(did(actors.bulk_delete_actors(&labelled).await.unwrap()), (2, false));
    assert!(actors.get(&account("bolt", 1)).await.unwrap().is_some());
    for nothing in [BulkActorsRequest::default(), BulkActorsRequest::prefix(""), BulkActorsRequest::addresses([])] {
        assert_problem(actors.bulk_delete_actors(&nothing).await, 400, pt::BAD_REQUEST);
    }
}

#[tokio::test]
async fn a_state_is_replaced_at_the_version_that_was_read() {
    let (actors, _, _) = client_test(|r| r).await;
    let address = acme().address().unwrap();
    assert!(actors.replace_state(&address, json!({"balance": 1}), 0).await.unwrap().is_none(), "no such actor");
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    let now = actors.replace_state(&address, json!({"balance": 7}), 0).await.unwrap().expect("replaced");
    assert_eq!((now.version, balance(&actors, &acme()).await), (1, Some(7)));
    let again = actors.replace_state(&address, json!({"balance": 8}), 0).await;
    assert_problem(again, 409, pt::STATE_VERSION_CHANGED);
    assert_problem(actors.replace_state(&address, json!({"balance": "x"}), 1).await, 422, pt::INVALID_STATE);
    let unknown = ActorAddress::parse("nope/1").unwrap();
    assert_problem(actors.replace_state(&unknown, json!({}), 0).await, 404, pt::NO_SUCH_TYPE);

    let gate = MessageId::random().to_string();
    let held = actors.send(&acme(), AccountMsg::Hold { gate: gate.clone() }).await.unwrap();
    eventually(async || actors.turn(&address).await.unwrap().is_some()).await;
    assert_problem(actors.replace_state(&address, json!({"balance": 8}), 1).await, 409, pt::TURN_RUNNING);
    gates::open(&gate);
    eventually(async || actors.status(&held.id).await.unwrap().unwrap().status == MessageState::Done).await;
    assert_eq!(balance(&actors, &acme()).await, Some(7));
}

#[tokio::test]
async fn a_type_is_paused_and_resumed_and_an_unknown_one_is_not() {
    let (actors, _, _) = client_test(|r| r).await;
    let account = TypeName::parse("account").unwrap();
    let paused = async || actors.get_type(&account).await.unwrap().unwrap().paused;
    assert!(!paused().await);
    assert!(actors.pause_type(&account).await.unwrap());
    assert!(paused().await);
    let listed = actors.types().await.unwrap();
    assert_eq!(listed.iter().filter(|t| t.paused).map(|t| t.name.as_str()).collect::<Vec<_>>(), ["account"]);
    assert!(actors.resume_type(&account).await.unwrap());
    assert!(!paused().await);
    let unknown = TypeName::parse("nope").unwrap();
    assert!(!actors.pause_type(&unknown).await.unwrap());
    assert!(!actors.resume_type(&unknown).await.unwrap());
}

#[tokio::test]
async fn remove_type_answers_removed_absent_and_in_use() {
    let (actors, _, _) = client_test(|r| r).await;
    let beacon = TypeName::parse("beacon").unwrap();
    actors.create(&acme(), &AccountState::default()).await.unwrap();
    assert_eq!(actors.remove_type(&TypeName::parse("account").unwrap()).await.unwrap(), RemoveTypeResult::InUse);
    assert_eq!(actors.remove_type(&beacon).await.unwrap(), RemoveTypeResult::Removed);
    assert_eq!(actors.remove_type(&beacon).await.unwrap(), RemoveTypeResult::Absent);
    assert!(actors.get_type(&beacon).await.unwrap().is_none());
    assert!(actors.delete(&acme()).await.unwrap());
    assert_eq!(actors.remove_type(&TypeName::parse("account").unwrap()).await.unwrap(), RemoveTypeResult::Removed);
}

/// A server whose node hosts nothing, behind a layer that records the body of every `PUT /types/…`.
async fn registry_test() -> (ActorClient, Arc<Mutex<Vec<Value>>>) {
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = bodies.clone();
    let system = node_with(|b| b).await;
    let app = actor_api(system).layer(middleware::from_fn(move |req: Request, next: Next| {
        let seen = seen.clone();
        async move {
            if req.method() != Method::PUT {
                return next.run(req).await;
            }
            let (parts, body) = req.into_parts();
            let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
            seen.lock().unwrap().push(serde_json::from_slice(&bytes).unwrap());
            next.run(Request::from_parts(parts, Body::from(bytes))).await
        }
    }));
    (ActorClient::new(serve(app).await), bodies)
}

/// type-registry, Scenario: Typed registration. The stored hash is the generated one, an equal contract answers the
/// first descriptions, and only the schemas cross the wire, also for a contract that carries another hash.
#[tokio::test]
async fn a_generated_contract_is_registered_over_http_without_a_handler() {
    let (actors, bodies) = registry_test().await;
    let generated = cicada::actor::contract_of::<AccountActor>().unwrap();
    let stored = actors.register_type(&generated).await.unwrap();
    assert_eq!((stored.name.as_str(), stored.hash.as_str()), ("account", generated.hash()));
    assert_eq!(&stored.state, generated.state_schema());
    assert_eq!(&stored.messages, generated.message_schemas());
    assert_eq!(actors.get_type(&TypeName::parse("account").unwrap()).await.unwrap(), Some(stored.clone()));

    let mut reworded = generated.message_schemas().clone();
    reworded.values_mut().for_each(|s| s["description"] = json!("reworded"));
    let reworded = Contract::new(generated.type_name().clone(), generated.state_schema().clone(), reworded);
    let def = cicada::store::TypeDef { contract_hash: "sha256:supplied".into(), ..reworded.to_type_def() };
    let carrying = Contract::of(&def).unwrap();
    assert_eq!(actors.register_type(&carrying).await.unwrap(), stored, "the first descriptions stay");

    for body in bodies.lock().unwrap().iter() {
        let keys: Vec<&str> = body.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["state", "messages"], "{body}");
        assert!(!body.to_string().contains("sha256:"), "{body}");
    }
    assert_eq!(bodies.lock().unwrap().len(), 2);
}

/// type-registry, Scenario: Typed registration; Requirement: Versions on the HTTP API. A contract at version 1 sends no
/// version fields, a higher version sends them and replaces the type, and a lower one is a conflict.
#[tokio::test]
async fn a_higher_version_is_sent_and_replaces_the_type_and_the_defaults_are_left_out() {
    let (actors, bodies) = registry_test().await;
    let generated = cicada::actor::contract_of::<AccountActor>().unwrap();
    let v1 = actors.register_type(&generated).await.unwrap();
    assert_eq!((v1.version, v1.base_version), (1, 0));
    let newer = Contract::new(generated.type_name().clone(), json!({}), Default::default()).versioned(2, 1);
    let v2 = actors.register_type(&newer).await.unwrap();
    assert_eq!((v2.hash.as_str(), v2.version, v2.base_version), (newer.hash(), 2, 1), "a replace answers the type");
    assert_eq!(actors.get_type(&TypeName::parse("account").unwrap()).await.unwrap(), Some(v2.clone()));
    assert_problem(actors.register_type(&generated).await, 409, pt::CONTRACT_CONFLICT);

    let bodies = bodies.lock().unwrap();
    let keys = |body: &Value| body.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&bodies[0]), ["state", "messages"], "version 1 and base version 0 are left out");
    assert_eq!(keys(&bodies[1]), ["state", "messages", "version", "baseVersion"]);
    assert_eq!((bodies[1]["version"].clone(), bodies[1]["baseVersion"].clone()), (json!(2), json!(1)));
}

/// ADR 0118: a first state crosses the wire, also as a worker registers it and lists the types, with one hash.
#[tokio::test]
async fn a_first_state_is_registered_and_read_back_and_a_send_creates_the_actor() {
    use cicada::runtime::{RegisterContractResult, TurnSource};
    let (actors, bodies) = registry_test().await;
    let generated = cicada::actor::contract_of::<AccountActor>().unwrap();
    let contract = generated.clone().with_create_on_send(Some(json!({"balance": 5})));
    let stored = actors.register_type(&contract).await.unwrap();
    assert_eq!((stored.hash.as_str(), &stored.create_on_send), (contract.hash(), &Some(json!({"balance": 5}))));
    assert_eq!(bodies.lock().unwrap()[0]["createOnSend"], json!({"balance": 5}));
    let listed = TurnSource::list_types(&actors).await.unwrap().types;
    assert_eq!(Contract::of(&listed[0]).unwrap().create_on_send(), contract.create_on_send());
    assert_eq!(Contract::from_json(&listed[0].contract).unwrap().hash(), contract.hash());
    match TurnSource::register_contract(&actors, &generated).await.unwrap() {
        RegisterContractResult::Conflict { existing, requested_hash, .. } => {
            assert_eq!((existing.contract.hash(), requested_hash.as_str()), (contract.hash(), generated.hash()));
        }
        other => panic!("{other:?}"),
    }

    let account = account("acme", 9);
    let receipt = actors.send(&account, AccountMsg::Deposit { amount: 1 }).await.unwrap();
    assert!(!receipt.duplicate);
    let state = actors.state::<_, Value>(&account).await.unwrap();
    assert_eq!(state, Some(json!({"balance": 5})));
}

/// type-registry, Scenario: Typed registration, a conflict and an invalid contract are ordinary problems.
#[tokio::test]
async fn a_refused_registration_is_a_problem() {
    let (actors, _) = registry_test().await;
    let generated = cicada::actor::contract_of::<AccountActor>().unwrap();
    actors.register_type(&generated).await.unwrap();
    let other = Contract::new(generated.type_name().clone(), json!({}), Default::default());
    assert_problem(actors.register_type(&other).await, 409, pt::CONTRACT_CONFLICT);
    let invalid = Contract::new(TypeName::parse("broken").unwrap(), json!(null), Default::default());
    assert_problem(actors.register_type(&invalid).await, 422, pt::INVALID_CONTRACT);
    let types = actors.types().await.unwrap();
    assert_eq!(types.len(), 1);
    assert_eq!(types[0].hash, generated.hash());
}

/// type-registry, Scenario: The accepted schema depth boundary, through the client's parser: 120 levels read back
/// through `get_type` and `types`, 121 are refused.
#[tokio::test]
async fn schemas_at_the_depth_bound_read_back_through_the_client() {
    let (actors, _) = registry_test().await;
    let deep = |levels: usize| (1..levels).fold(json!({}), |inner, _| json!({"not": inner}));
    let messages = |levels: usize| std::collections::BTreeMap::from([("Go".to_owned(), deep(levels))]);
    let name = TypeName::parse("deep").unwrap();
    let beyond = Contract::new(name.clone(), deep(121), messages(1));
    assert_problem(actors.register_type(&beyond).await, 422, pt::INVALID_CONTRACT);
    let at_bound = Contract::new(name.clone(), deep(120), messages(120));
    let stored = actors.register_type(&at_bound).await.unwrap();
    assert_eq!(stored.hash, at_bound.hash());
    assert_eq!(actors.get_type(&name).await.unwrap().unwrap().state, deep(120));
    assert_eq!(actors.types().await.unwrap()[0].messages["Go"], deep(120));
}

#[tokio::test]
async fn health_follows_the_node() {
    let (actors, _, system) = client_test(|r| r).await;
    assert!(actors.health().await.unwrap());
    system.stop().await;
    assert!(!actors.health().await.unwrap());
}

#[tokio::test]
async fn the_clients_own_configuration_authenticates_and_non_api_errors_are_errors_too() {
    const BASIC: &str = "Basic c3ZjOnNlY3JldA=="; // svc:secret
    let system = node_with(|b| b.host(AccountActor)).await;
    let app = actor_api(system).layer(middleware::from_fn(|req: Request, next: Next| async move {
        if req.headers().get(header::AUTHORIZATION).is_some_and(|v| v == BASIC) {
            next.run(req).await
        } else {
            (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Basic")]).into_response()
        }
    }));
    let base = serve(app).await;
    let authed = reqwest::Client::builder()
        .default_headers([(header::AUTHORIZATION, HeaderValue::from_static(BASIC))].into_iter().collect())
        .build()
        .unwrap();
    let actors = ActorClient::with_client(&base, authed.clone());
    assert!(actors.health().await.unwrap());
    assert!(actors.create(&acme(), &AccountState::default()).await.unwrap().created);

    let anonymous = ActorClient::new(&base);
    let e = anonymous.health().await.unwrap_err();
    assert_eq!(e.status(), Some(401));
    assert_eq!(e.problem().unwrap().problem_type, "about:blank");
    assert_eq!(e.problem().unwrap().title, "Unauthorized");

    // A 404 that is not the API's own (wrong base URL) is not mistaken for "absent".
    let wrong_base = ActorClient::with_client(format!("{base}/wrong"), authed);
    assert_eq!(wrong_base.get(&acme()).await.unwrap_err().status(), Some(404));
}

/// A successful answer that is not UTF-8 is an error: with U+FFFD in it, the state read would not be the one stored. The
/// text of a failure is only shown, so its status and what can be read of it are kept.
#[tokio::test]
async fn a_successful_answer_that_is_not_utf_8_is_refused() {
    let answer =
        |status: StatusCode| Router::new().fallback(async move || (status, b"{\"note\": \"caf\xe9\"}".to_vec()));
    let actors = ActorClient::new(serve(answer(StatusCode::OK)).await);
    let error = actors.get(&acme()).await.unwrap_err();
    assert!(matches!(&error, ClientError::Body(why) if why.contains("not UTF-8")), "{error:?}");
    let address = acme().address().unwrap();
    let error = cicada::ActorCalls::read_state(&actors, &address).await.unwrap_err();
    assert!(matches!(&error, ActorApiError::Fatal(why) if why.contains("not UTF-8")), "{error:?}");

    let actors = ActorClient::new(serve(answer(StatusCode::INTERNAL_SERVER_ERROR)).await);
    let error = actors.get(&acme()).await.unwrap_err();
    assert!(error.status() == Some(500) && error.to_string().contains("caf\u{fffd}"), "{error:?}");
}

#[test]
#[should_panic(expected = "send_attempts must be at least 1")]
fn zero_send_attempts_are_refused() {
    let _ = ActorClient::new("http://localhost").send_attempts(0);
}

#[tokio::test]
async fn node_lookup_keeps_the_id_in_one_path_segment() {
    let paths = Arc::new(Mutex::new(Vec::new()));
    let seen = paths.clone();
    let app = Router::new().fallback(move |req: Request| async move {
        seen.lock().unwrap().push(req.uri().path().to_owned());
        let problem = json!({"type": pt::NO_SUCH_NODE, "title": "No such node", "status": 404});
        (StatusCode::NOT_FOUND, axum::Json(problem))
    });
    let actors = ActorClient::new(format!("{}/api", serve(app).await));

    for id in [".", ".."] {
        let error = actors.node(&NodeId::new(id).unwrap()).await.unwrap_err();
        assert!(matches!(&error, ClientError::Invalid(why) if why.contains(&format!("'{id}'"))), "{error:?}");
        assert!(paths.lock().unwrap().is_empty(), "sent a request for {id}");
    }
    for id in ["n.2/a", "%2E"] {
        assert!(actors.node(&NodeId::new(id).unwrap()).await.unwrap().is_none());
    }
    assert_eq!(*paths.lock().unwrap(), ["/api/nodes/n.2%2Fa", "/api/nodes/%252E"]);
}

/// Scenario: New and old HTTP shapes, on the client: a node of a newer server has its details, one of an older server
/// none, and an explicit null reads as none.
#[tokio::test]
async fn node_details_are_read_when_present_and_none_when_absent_or_null() {
    use axum::routing::get;
    let node = |details: serde_json::Value| {
        let mut view = json!({"id": "n1", "hosted": ["acme"], "startedAt": "2026-11-15T10:00:00Z",
            "lastSeen": "2026-11-15T10:00:10Z", "status": "alive", "runningTurns": 0});
        view.as_object_mut().unwrap().extend(details.as_object().unwrap().clone());
        view
    };
    let new = node(json!({"hostname": "web-1", "cicadaVersion": "0.19.0", "label": " billing "}));
    let (old, null) = (node(json!({})), node(json!({"hostname": null, "cicadaVersion": null, "label": null})));
    let details = |v: &cicada::api::NodeView| (v.hostname.clone(), v.cicada_version.clone(), v.label.clone());
    let none = (None, None, None);
    for (served, expected) in [
        (new, (Some("web-1".to_owned()), Some("0.19.0".to_owned()), Some(" billing ".to_owned()))),
        (old, none.clone()),
        (null, none),
    ] {
        let (list, mut detail) = (json!({"items": [served.clone()]}), served);
        detail["turns"] = json!([]);
        let app = Router::new()
            .route("/nodes", get(move || async move { axum::Json(list) }))
            .route("/nodes/n1", get(move || async move { axum::Json(detail) }));
        let actors = ActorClient::new(serve(app).await);
        assert_eq!(details(&actors.nodes().await.unwrap()[0]), expected);
        let one = actors.node(&NodeId::new("n1").unwrap()).await.unwrap().unwrap();
        assert_eq!((details(&one.node), one.turns.len()), (expected, 0));
    }
}

/// Scenario: The client lists workers (ADR 0084): after a worker leased through the server, `workers()` returns it with
/// its hosted types.
#[tokio::test]
async fn workers_lists_a_worker_that_leased_through_the_server() {
    let (actors, _, system) = client_test(|r| r).await;
    assert!(actors.workers().await.unwrap().is_empty());
    let hash = cicada::actor::contract_of::<AccountActor>().unwrap().hash().to_owned();
    let types = [(cicada::TypeName::parse("account").unwrap(), hash)].into();
    let owner = NodeId::new("worker-7").unwrap();
    assert!(matches!(
        cicada::runtime::TurnSource::lease_turns(&actors, &owner, &types, 1).await.unwrap(),
        cicada::runtime::LeaseTurnsResult::Leased(leases) if leases.is_empty()
    ));
    // The row is written in a task of its own, after the lease answered.
    eventually(async || !actors.workers().await.unwrap().is_empty()).await;
    let workers = actors.workers().await.unwrap();
    assert_eq!(workers.len(), 1, "{workers:?}");
    assert_eq!((workers[0].id.clone(), workers[0].hosted.clone()), (owner.clone(), vec!["account".to_owned()]));
    assert_eq!((workers[0].status, workers[0].running_turns), (cicada::runtime::NodeHealth::Alive, 0));
    assert!(actors.nodes().await.unwrap().iter().all(|n| n.id.as_str() != "worker-7"), "no node row");

    let one = actors.worker(&owner).await.unwrap().unwrap();
    assert_eq!((&one.worker, one.turns.len()), (&workers[0], 0));
    assert_eq!(one.worker.about, None);
    let about = cicada::runtime::WorkerAbout { label: Some("scans".into()), ..Default::default() };
    let other = NodeId::new("vm/8").unwrap();
    cicada::runtime::TurnSource::lease_turns_about(&actors, &other, &types, 1, Some(&about)).await.unwrap();
    eventually(async || actors.worker(&other).await.unwrap().is_some()).await;
    assert_eq!(actors.worker(&other).await.unwrap().unwrap().worker.about, Some(about));
    assert!(actors.worker(&NodeId::new("nobody").unwrap()).await.unwrap().is_none());
    assert!(matches!(actors.worker(&NodeId::new("..").unwrap()).await, Err(ClientError::Invalid(_))));
    system.stop().await;
}

#[tokio::test]
async fn nodes_turns_mailbox_actions_retry_and_bulk() {
    let (actors, _, system) = client_test(|r| r).await;
    let acme_address = acme().address().unwrap();
    actors.create(&acme(), &AccountState::default()).await.unwrap();

    // Nodes and running turns.
    let node_id = system.node_id().clone();
    eventually(async || !actors.nodes().await.unwrap().is_empty()).await;
    assert_eq!(actors.nodes().await.unwrap()[0].id, node_id);
    assert!(actors.node(&NodeId::new("nope").unwrap()).await.unwrap().is_none());
    let serving = actors.serving_node().await.unwrap();
    assert_eq!((serving.id, serving.settings.clone()), (node_id.clone(), system.settings()));
    assert_eq!(serving.caller, cicada::api::CallerView::default(), "this host has no token check");
    assert_eq!(actors.nodes().await.unwrap()[0].settings, Some(serving.settings));

    let gate = MessageId::random().to_string();
    let held = actors.send(&acme(), AccountMsg::Hold { gate: gate.clone() }).await.unwrap();
    eventually(async || actors.status(&held.id).await.unwrap().unwrap().status == MessageState::Running).await;
    assert_eq!(actors.node(&node_id).await.unwrap().unwrap().turns[0].message_id, held.id);
    assert_eq!(actors.turns(Some(&node_id), "", None, None).await.unwrap().items.len(), 1);
    assert_eq!(actors.turn(&acme_address).await.unwrap().unwrap().message_id, held.id);

    // The mailbox marks the running message; pause, purge and resume.
    let queued = actors.send(&acme(), AccountMsg::Deposit { amount: 1 }).await.unwrap();
    let mailbox = actors.mailbox(&acme_address, None, None).await.unwrap().unwrap();
    assert_eq!(mailbox.items[0].state, MessageState::Running);
    assert_eq!(mailbox.items[1].state, MessageState::Pending);
    assert!(actors.pause_mailbox(&acme_address).await.unwrap());
    assert!(actors.get(&acme()).await.unwrap().unwrap().paused);
    assert_eq!(actors.purge_mailbox(&acme_address).await.unwrap(), Some(1));
    assert_eq!(actors.status(&queued.id).await.unwrap().unwrap().status, MessageState::Purged);
    assert!(actors.resume_mailbox(&acme_address).await.unwrap());

    // Cancelling the running turn takes effect at the next heartbeat.
    assert!(actors.cancel_turn(&acme_address).await.unwrap());
    eventually(async || actors.status(&held.id).await.unwrap().unwrap().status == MessageState::Cancelled).await;
    assert!(actors.turn(&acme_address).await.unwrap().is_none());
    assert!(!actors.cancel_turn(&acme_address).await.unwrap());
    gates::open(&gate);

    // Retrying the cancelled message; deliver now; bulk.
    let again = actors.retry(&held.id).await.unwrap().unwrap();
    assert_ne!(again.id, held.id);
    assert!(actors.retry(&MessageId::random()).await.unwrap().is_none());
    assert_problem(actors.retry(&queued.id).await, 409, pt::MESSAGE_NOT_RETRYABLE);

    let later = actors.send_with(&acme(), AccountMsg::Deposit { amount: 2 }, hour()).await.unwrap();
    assert_eq!(actors.deliver_now(&later.id).await.unwrap().unwrap().id, later.id);
    eventually(async || actors.status(&later.id).await.unwrap().unwrap().status == MessageState::Done).await;
    assert!(actors.deliver_now(&MessageId::random()).await.unwrap().is_none());

    let delayed = actors.send_with(&acme(), AccountMsg::Deposit { amount: 3 }, hour()).await.unwrap();
    let result = actors.bulk_cancel(&BulkRequest::ids(vec![delayed.id.clone(), held.id.clone()])).await.unwrap();
    assert_eq!((result.affected, result.more), (1, false));
    assert_eq!(actors.bulk_retry(&BulkFailuresRequest::ids(vec![delayed.id.clone()])).await.unwrap().affected, 1);

    // The filter of a listing, in a bulk retry and a dismissal.
    let mut booms = Vec::new();
    for _ in 0..2 {
        booms.push(actors.send_and_wait(&acme(), AccountMsg::Explode, LONG).await.unwrap().id);
    }
    let filter = || BulkFailuresRequest { error_contains: Some("boom".into()), ..BulkFailuresRequest::prefix("") };
    let until = actors.status(&booms[1]).await.unwrap().unwrap().finished_at;
    let first = BulkFailuresRequest { until, ..filter() };
    assert_eq!(actors.bulk_dismiss(&first).await.unwrap().affected, 1);
    assert!(actors.status(&booms[0]).await.unwrap().unwrap().dismissed_at.is_some());
    assert_eq!(actors.bulk_retry(&filter()).await.unwrap().affected, 1);
    assert!(actors.status(&booms[1]).await.unwrap().unwrap().retried_by.is_some());
    assert_problem(actors.bulk_dismiss(&BulkFailuresRequest::default()).await, 400, pt::BAD_REQUEST);

    assert_problem(
        actors.bulk_cancel(&BulkRequest { ids: Some(vec![]), prefix: Some("a".into()), message_type: None }).await,
        400,
        pt::BAD_REQUEST,
    );
}

#[test]
fn errors_read_as_status_title_and_detail() {
    let e = ClientError::Api(cicada::api::Problem {
        problem_type: pt::NO_SUCH_TYPE.into(),
        title: "No such actor type".into(),
        status: 404,
        detail: Some("No registered actor type matches nope/x".into()),
        instance: None,
    });
    assert_eq!(e.to_string(), "404 No such actor type: No registered actor type matches nope/x");
}

/// Every route the client calls is in the OpenAPI document of the server.
#[test]
fn the_client_only_calls_documented_routes() {
    let document = cicada_axum::openapi_document();
    let used = [
        ("put", "/actors/{type}/{key}"),
        ("get", "/actors/{type}/{key}"),
        ("delete", "/actors/{type}/{key}"),
        ("get", "/actors"),
        ("post", "/actors/{type}/{key}/messages"),
        ("get", "/actors/{type}/{key}/mailbox"),
        ("post", "/actors/{type}/{key}/mailbox/pause"),
        ("post", "/actors/{type}/{key}/mailbox/resume"),
        ("post", "/actors/{type}/{key}/mailbox/purge"),
        ("get", "/actors/{type}/{key}/turn"),
        ("post", "/actors/{type}/{key}/turn/cancel"),
        ("get", "/messages"),
        ("get", "/messages/{id}"),
        ("get", "/messages/{id}/caused"),
        ("post", "/messages/{id}/cancel"),
        ("post", "/messages/{id}/retry"),
        ("post", "/messages/{id}/deliver-now"),
        ("post", "/actors/bulk-pause"),
        ("post", "/actors/bulk-resume"),
        ("post", "/actors/bulk-delete"),
        ("post", "/messages/bulk-cancel"),
        ("post", "/messages/bulk-retry"),
        ("post", "/messages/bulk-dismiss"),
        ("get", "/node"),
        ("get", "/nodes"),
        ("get", "/nodes/{node}"),
        ("get", "/turns"),
        ("get", "/outcomes"),
        ("get", "/stats"),
        ("get", "/types"),
        ("get", "/types/{name}"),
        ("put", "/types/{name}"),
        ("delete", "/types/{name}"),
        ("post", "/types/{name}/pause"),
        ("post", "/types/{name}/resume"),
        ("get", "/health"),
    ];
    for (method, path) in used {
        assert!(document["paths"][path][method].is_object(), "{method} {path}");
    }
}

fn pin(id: &str) -> CreateOptions {
    CreateOptions::new().pinned_to(NodeId::new(id).unwrap())
}

/// Scenarios: Wire and client compatibility; Operator diagnosis (ADR 0052). A pin travels as `pinnedTo`, the create
/// answers only address and created, so a caller reads the pin back; an existing actor keeps its own; the state listing
/// carries it; a pin beyond its bounds and an unknown field are `400`.
#[tokio::test]
async fn a_pinned_create_is_read_back_and_bad_pins_are_bad_requests() {
    let (actors, base, _) = client_test(|r| r).await;
    let created = actors.create_with(&acme(), &AccountState::default(), pin("host-a")).await.unwrap();
    assert!(created.created);
    assert_eq!(actors.get(&acme()).await.unwrap().unwrap().pinned_to, Some(NodeId::new("host-a").unwrap()));
    let address = acme().address().unwrap();
    let again = actors.create_actor_with(&address, json!({}), pin("host-b")).await.unwrap();
    assert!(!again.created, "exists");
    assert_eq!(actors.get(&acme()).await.unwrap().unwrap().pinned_to, Some(NodeId::new("host-a").unwrap()));
    actors.create(&account("acme", 8), &AccountState::default()).await.unwrap();
    let states = actors.list_actors_with_state("account/", None, None).await.unwrap().items;
    let pins: Vec<Option<&str>> = states.iter().map(|v| v.pinned_to.as_ref().map(NodeId::as_str)).collect();
    assert_eq!(pins, [Some("host-a"), None]);

    let other = account("acme", 9);
    for bad in [pin(&"x".repeat(201)), pin("a\0b")] {
        let e = actors.create_with(&other, &AccountState::default(), bad).await.unwrap_err();
        assert_eq!(e.status(), Some(400), "{e:?}");
    }
    let url = format!("{base}/actors/account/acme:9");
    let http = reqwest::Client::new();
    for body in [r#"{"state":{},"pinnedTo":""}"#, r#"{"state":{},"pinned":"host-a"}"#, r#"{"state":{},"pinnedTo":7}"#] {
        let response = http.put(&url).header("content-type", "application/json").body(body).send().await.unwrap();
        assert_eq!(response.status(), 400, "{body}");
    }
    assert!(actors.get(&other).await.unwrap().is_none(), "nothing was created");
    let response =
        http.put(&url).header("content-type", "application/json").body(r#"{"state":{},"pinnedTo":null}"#).send();
    assert_eq!(response.await.unwrap().status(), 201, "null is no pin");
    assert_eq!(actors.get(&other).await.unwrap().unwrap().pinned_to, None);
}

/// Labels (ADR 0098): the client sends them as `labels`, reads them back from the view and the state listing, an
/// existing actor keeps its own, and labels beyond their bounds are `400` and create nothing.
#[tokio::test]
async fn a_labelled_create_is_read_back_and_bad_labels_are_bad_requests() {
    let (actors, _, _) = client_test(|r| r).await;
    let options = CreateOptions::new().label("repo", "monorepo").label("kind", "account");
    assert!(actors.create_with(&acme(), &AccountState::default(), options).await.unwrap().created);
    let labels = |pairs: &[(&str, &str)]| -> std::collections::BTreeMap<String, String> {
        pairs.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())).collect()
    };
    let expected = labels(&[("kind", "account"), ("repo", "monorepo")]);
    assert_eq!(actors.get(&acme()).await.unwrap().unwrap().labels, expected);
    let address = acme().address().unwrap();
    let again = actors.create_actor_with(&address, json!({}), CreateOptions::new().label("repo", "other")).await;
    assert!(!again.unwrap().created, "exists");
    assert_eq!(actors.get(&acme()).await.unwrap().unwrap().labels, expected, "kept");
    actors.create(&account("acme", 8), &AccountState::default()).await.unwrap();
    let states = actors.list_actors_with_state("account/", None, None).await.unwrap().items;
    assert_eq!(states.iter().map(|v| v.labels.clone()).collect::<Vec<_>>(), [expected, labels(&[])]);

    let other = account("acme", 9);
    let many = (0..17).fold(CreateOptions::new(), |o, i| o.label(format!("l{i}"), "v"));
    for bad in [CreateOptions::new().label("Repo", "x"), CreateOptions::new().label("repo", ""), many] {
        let e = actors.create_with(&other, &AccountState::default(), bad).await.unwrap_err();
        assert_eq!(e.status(), Some(400), "{e:?}");
    }
    assert!(actors.get(&other).await.unwrap().is_none(), "nothing was created");
}

/// Scenario: Local and remote placement share semantics. A worker leasing as `worker-b` through server `server-a` runs
/// what is pinned to it and what is unpinned, never what is pinned to the server, and needs no node row.
#[tokio::test]
async fn a_worker_over_http_claims_under_its_own_id_not_the_servers() {
    let store = cicada::Store::memory();
    let config = cicada::runtime::NodeConfig {
        node_id: NodeId::new("server-a").unwrap(),
        poll_interval: Duration::from_millis(50),
        ..Default::default()
    };
    let server = ActorSystem::builder(store).config(config).build();
    server.start().await.unwrap();
    let base = serve(actor_api(server.clone())).await;
    let actors = ActorClient::new(&base);
    let worker_config = cicada::runtime::WorkerConfig {
        worker_id: NodeId::new("worker-b").unwrap(),
        poll_interval: Duration::from_millis(20),
        ..Default::default()
    };
    let worker =
        cicada::runtime::Worker::builder(ActorClient::new(&base)).host(AccountActor).config(worker_config).build();
    worker.start().await.expect("the worker starts over HTTP");
    let (mine, servers, free) = (account("p", 1), account("p", 2), account("p", 3));
    actors.create_with(&mine, &AccountState::default(), pin("worker-b")).await.unwrap();
    actors.create_with(&servers, &AccountState::default(), pin("server-a")).await.unwrap();
    actors.create(&free, &AccountState::default()).await.unwrap();
    let mut held = None;
    for r in [&mine, &servers, &free] {
        let receipt = actors.send(r, AccountMsg::Deposit { amount: 5 }).await.unwrap();
        if r == &servers {
            held = Some(receipt.id);
        }
    }
    eventually(async || balance(&actors, &mine).await == Some(5) && balance(&actors, &free).await == Some(5)).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(balance(&actors, &servers).await, Some(0), "pinned to the server, which hosts nothing");
    let status = actors.status(&held.unwrap()).await.unwrap().unwrap();
    assert_eq!(status.status, MessageState::Pending);
    let nodes = actors.nodes().await.unwrap();
    assert!(nodes.iter().all(|n| n.id.as_str() != "worker-b"), "no node row for the worker: {nodes:?}");
    worker.stop().await;
    server.stop().await;
}
