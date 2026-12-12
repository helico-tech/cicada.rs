//! Labels on the runtime (ADR 0098), on virtual time: creates with labels from outside and inside a turn (typed, raw,
//! child), the bounds checked at the call, creates of one actor in one turn that disagree on their labels, and children
//! that inherit their parent's labels; the label filter of both listings.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::common::*;
use crate::address::ActorAddress;
use crate::prelude::*;
use crate::runtime::{CreateActorResult, OpError};
use crate::store::OutcomeStatus;
use crate::turn::TurnError;
use crate::{ActorFilter, ActorSystem, CreateOptions};

/// type `tag`, key `{id}`: keeps nothing.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Tag {
    id: String,
}

impl ActorRef for Tag {
    const TYPE: &'static str = "tag";
    type Message = TagMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum TagMsg {
    /// Creates `tag/{key}` as a child with `own` labels, and `tag/{key}-raw` by its raw address as a child with none.
    Children { key: String, own: BTreeMap<String, String> },
    /// Creates `tag/{key}` independently with no labels.
    Independent { key: String },
    /// Creates `tag/{key}` with `a=1`, then with none, with `a=2` and with `a=1` again; logs the answers.
    Conflict { key: String },
    /// Creates `tag/{key}` with labels beyond their bounds, typed and raw; logs the answers.
    Bad { key: String },
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct TagState {
    #[serde(default)]
    log: Vec<String>,
}

fn answer(result: Result<(), TurnError>) -> String {
    match result {
        Ok(()) => "ok".to_owned(),
        Err(TurnError::Invalid(_)) => "invalid".to_owned(),
        Err(e) => format!("other: {e}"),
    }
}

fn labelled(pairs: &[(&str, &str)]) -> CreateOptions {
    pairs.iter().fold(CreateOptions::new(), |options, (n, v)| options.label(*n, *v))
}

fn labels(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    labelled(pairs).labels
}

struct TagActor;

impl Actor for TagActor {
    type Ref = Tag;
    type State = TagState;

    async fn handle(&self, turn: &mut Turn<Self>, message: TagMsg) -> HandlerResult {
        match message {
            TagMsg::Children { key, own } => {
                let options = own.into_iter().fold(CreateOptions::new(), |o, (n, v)| o.label(n, v));
                turn.create_child_with(&Tag { id: key.clone() }, &TagState::default(), options)?;
                let raw = ActorAddress::parse(&format!("tag/{key}-raw"))?;
                turn.create_child_raw(&raw, json!({})).await?;
            }
            TagMsg::Independent { key } => turn.create(&Tag { id: key }, &TagState::default())?,
            TagMsg::Conflict { key } => {
                let tag = Tag { id: key };
                let answers = [
                    answer(turn.create_with(&tag, &TagState::default(), labelled(&[("a", "1")]))),
                    answer(turn.create(&tag, &TagState::default())),
                    answer(turn.create_with(&tag, &TagState::default(), labelled(&[("a", "2")]))),
                    answer(turn.create_with(&tag, &TagState::default(), labelled(&[("a", "1")]))),
                ];
                turn.state_mut().log.push(answers.join(","));
            }
            TagMsg::Bad { key } => {
                let tag = Tag { id: key.clone() };
                let many = (0..17).fold(CreateOptions::new(), |o, i| o.label(format!("l{i}"), "v"));
                let mut answers: Vec<String> =
                    [labelled(&[("Repo", "x")]), labelled(&[("repo", "")]), labelled(&[("repo", "a\u{7}")]), many]
                        .into_iter()
                        .map(|options| answer(turn.create_with(&tag, &TagState::default(), options)))
                        .collect();
                let raw = ActorAddress::parse(&format!("tag/{key}-raw"))?;
                answers.push(answer(turn.create_raw_with(&raw, json!({}), labelled(&[("repo", "")])).await));
                turn.state_mut().log.push(answers.join(","));
            }
        }
        Ok(())
    }
}

fn tag(id: &str) -> Tag {
    Tag { id: id.to_owned() }
}

async fn labels_of(system: &ActorSystem, id: &str) -> BTreeMap<String, String> {
    system.get_actor(&tag(id).address().unwrap()).await.unwrap().expect("exists").labels
}

async fn last_log(system: &ActorSystem, id: &str) -> String {
    let state = system.get_actor(&tag(id).address().unwrap()).await.unwrap().unwrap().state;
    serde_json::from_value::<TagState>(state).unwrap().log.last().cloned().unwrap_or_default()
}

/// Scenarios: Create with labels; Inherit and override; Independent creates inherit nothing; a raw child inherits too.
#[tokio::test(start_paused = true)]
async fn a_turn_creates_labelled_children_that_inherit_and_independent_actors_that_do_not() {
    let a = node(virtual_store(), "node-a").host(TagActor).build();
    a.initialize().await.unwrap();
    let root = labelled(&[("repo", "monorepo"), ("kind", "run")]);
    assert_eq!(a.create_with(&tag("run"), &TagState::default(), root).await.unwrap(), CreateActorResult::Created);
    assert_eq!(labels_of(&a, "run").await, labels(&[("repo", "monorepo"), ("kind", "run")]));

    let m = accepted(
        a.send(&tag("run"), TagMsg::Children { key: "fetch".into(), own: labels(&[("kind", "fetch")]) }).await.unwrap(),
    );
    let free = accepted(a.send(&tag("run"), TagMsg::Independent { key: "free".into() }).await.unwrap());
    assert_eq!(a.run_due_turns(10).await.unwrap() + a.run_due_turns(10).await.unwrap(), 2, "one turn at a time");
    assert_eq!(a.outcome(&m.id).await.unwrap().map(|o| o.status), Some(OutcomeStatus::Done));
    assert_eq!(a.outcome(&free.id).await.unwrap().map(|o| o.status), Some(OutcomeStatus::Done));
    assert_eq!(labels_of(&a, "fetch").await, labels(&[("repo", "monorepo"), ("kind", "fetch")]), "own value wins");
    assert_eq!(labels_of(&a, "fetch-raw").await, labels(&[("repo", "monorepo"), ("kind", "run")]), "a raw child");
    assert_eq!(labels_of(&a, "free").await, BTreeMap::new(), "an independent create inherits nothing");

    accepted(a.send(&tag("fetch"), TagMsg::Children { key: "agent".into(), own: BTreeMap::new() }).await.unwrap());
    a.run_due_turns(10).await.unwrap();
    assert_eq!(labels_of(&a, "agent").await, labels(&[("repo", "monorepo"), ("kind", "fetch")]), "a grandchild");
}

/// Scenarios: Reject labels beyond the bounds; Keep the labels of an existing actor, in one turn.
#[tokio::test(start_paused = true)]
async fn creates_in_a_turn_with_bad_or_disagreeing_labels_fail_at_the_call() {
    let a = node(virtual_store(), "node-a").host(TagActor).build();
    a.initialize().await.unwrap();
    a.create(&tag("t"), &TagState::default()).await.unwrap();

    accepted(a.send(&tag("t"), TagMsg::Conflict { key: "x".into() }).await.unwrap());
    a.run_due_turns(10).await.unwrap();
    assert_eq!(last_log(&a, "t").await, "ok,invalid,invalid,ok", "creates of one actor in one turn must agree");
    assert_eq!(labels_of(&a, "x").await, labels(&[("a", "1")]), "the agreeing creates landed");

    accepted(a.send(&tag("t"), TagMsg::Bad { key: "bad".into() }).await.unwrap());
    a.run_due_turns(10).await.unwrap();
    assert_eq!(last_log(&a, "t").await, "invalid,invalid,invalid,invalid,invalid");
    assert!(a.get_actor(&tag("bad").address().unwrap()).await.unwrap().is_none(), "nothing is buffered");
    assert!(a.get_actor(&tag("bad-raw").address().unwrap()).await.unwrap().is_none());
}

/// Labels from outside a turn: beyond their bounds they are invalid before anything is created; an existing actor keeps
/// its labels; a new life has the labels of its new create.
#[tokio::test(start_paused = true)]
async fn creates_from_outside_check_the_labels_first_and_keep_existing_ones() {
    let a = node(virtual_store(), "node-a").host(TagActor).build();
    let address = tag("s").address().unwrap();
    let refused = a.create_with(&tag("s"), &TagState::default(), labelled(&[("repo", "")])).await;
    assert!(matches!(refused, Err(OpError::Invalid(_))), "{refused:?}");
    let refused = a.create_actor_with(&address, json!({}), labelled(&[("9", "x")])).await;
    assert!(matches!(refused, Err(OpError::Invalid(_))), "{refused:?}");
    assert!(a.get_actor(&address).await.unwrap().is_none());

    let first = labelled(&[("repo", "monorepo")]);
    assert_eq!(a.create_actor_with(&address, json!({}), first).await.unwrap(), CreateActorResult::Created);
    let again = a.create_actor_with(&address, json!({}), labelled(&[("repo", "other")])).await.unwrap();
    let CreateActorResult::Exists(existing) = again else { panic!("{again:?}") };
    assert_eq!(existing.labels, labels(&[("repo", "monorepo")]), "the existing actor keeps its labels");

    a.delete_actor(&address).await.unwrap();
    let new = labelled(&[("repo", "next")]);
    assert_eq!(a.create_actor_with(&address, json!({}), new).await.unwrap(), CreateActorResult::Created);
    assert_eq!(labels_of(&a, "s").await, labels(&[("repo", "next")]), "a new life, new labels");
}

/// Scenarios: Filter across types; Every label must match. Both listings of the system take a filter, and a prefix as
/// they took before; a child is listed by the labels it inherited.
#[tokio::test(start_paused = true)]
async fn both_listings_filter_by_labels_and_still_take_a_prefix() {
    let a = node(virtual_store(), "node-a").host(TagActor).build();
    a.initialize().await.unwrap();
    let root = labelled(&[("repo", "monorepo"), ("finding", "f1")]);
    a.create_with(&tag("run"), &TagState::default(), root).await.unwrap();
    a.create_with(&tag("other"), &TagState::default(), labelled(&[("repo", "monorepo")])).await.unwrap();
    a.create(&tag("plain"), &TagState::default()).await.unwrap();
    accepted(a.send(&tag("run"), TagMsg::Children { key: "fetch".into(), own: BTreeMap::new() }).await.unwrap());
    a.run_due_turns(10).await.unwrap();

    let filter = ActorFilter::new().label("repo", "monorepo").label("finding", "f1");
    let addresses = a.list_actors(filter.clone(), None, 100).await.unwrap().items;
    let expected: Vec<ActorAddress> = ["fetch", "fetch-raw", "run"].map(|id| tag(id).address().unwrap()).into();
    assert_eq!(addresses, expected, "the parent and the children that inherited its labels");
    let snapshots = a.list_actors_with_state(filter, None, 2).await.unwrap();
    assert_eq!(snapshots.items.iter().map(|s| s.address.clone()).collect::<Vec<_>>(), expected[..2]);
    assert!(snapshots.items.iter().all(|s| s.labels["finding"] == "f1"));
    assert!(snapshots.next.is_some(), "a page of two of three");

    let repo = ActorFilter::prefix("tag/o").label("repo", "monorepo");
    assert_eq!(a.list_actors(repo, None, 100).await.unwrap().items, [tag("other").address().unwrap()]);
    assert_eq!(a.list_actors("tag/", None, 100).await.unwrap().items.len(), 5, "a prefix alone lists as before");
    let prefix = String::from("tag/p");
    assert_eq!(a.list_actors(&prefix, None, 100).await.unwrap().items, [tag("plain").address().unwrap()]);
    assert_eq!(a.list_actors_with_state(prefix, None, 100).await.unwrap().items.len(), 1);
}

/// Scenario: Refuse a malformed filter. A label beyond the bounds of a label, or more than 16, is invalid on both
/// listings.
#[tokio::test(start_paused = true)]
async fn a_listing_refuses_a_filter_beyond_the_bounds_of_a_label() {
    let a = node(virtual_store(), "node-a").host(TagActor).build();
    a.initialize().await.unwrap();
    let too_many = (0..17).fold(ActorFilter::new(), |f, i| f.label(format!("l{i}"), "v"));
    let bad = [
        ActorFilter::new().label("Repo", "x"),
        ActorFilter::new().label("repo", ""),
        ActorFilter::new().label("repo", "a\nb"),
        ActorFilter::new().label("repo", "x".repeat(101)),
        too_many,
    ];
    for filter in bad {
        let listed = a.list_actors(filter.clone(), None, 10).await;
        assert!(matches!(listed, Err(OpError::Invalid(_))), "{filter:?}: {listed:?}");
        let listed = a.list_actors_with_state(filter.clone(), None, 10).await;
        assert!(matches!(listed, Err(OpError::Invalid(_))), "{filter:?}: {listed:?}");
    }
    let sixteen = (0..16).fold(ActorFilter::new(), |f, i| f.label(format!("l{i}"), "v"));
    assert!(a.list_actors(sixteen, None, 10).await.unwrap().items.is_empty(), "16 labels are allowed");
}
