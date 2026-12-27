//! What the TUI asks the API: the data of a screen, the header summary, and actions.

use std::collections::BTreeSet;

use anyhow::{anyhow, bail};
use chrono::Utc;
use cicada::api::{
    ActorView, MailboxMessageView, MessageStatusView, OutcomeView, PageView, RunningTurnView, WatchView,
    WorkerDetailView,
};
use cicada::runtime::{NodeHealth, WorkerAbout};
use cicada::store::RemoveTypeResult;
use cicada::time::{Timestamp, format_instant};
use cicada::{ActorAddress, ActorFilter, OutcomesQuery};
use cicada_client::{ActorClient, CancelOutcome, ClientError, ClientResult};
use serde_json::{Value, json};

use super::app::{Action, Fact, Item, Kind, Overview, ScreenData, Summary, Target};
use super::grid::{GridRow, Rows};
use super::theme::{self, Tone};
use crate::operator;
use crate::output::{Columns, age, escaped, wire};

/// Rows per listing.
const LIMIT: usize = 1000;

/// The rows of `items`, narrow and wide, each cell escaped as in a table of the command line.
pub fn rows<T: Columns>(items: &[T], finished: bool, item: impl Fn(&T) -> Item) -> Rows {
    let now = Utc::now();
    let cells = |item: &T, wide| item.cells(wide, now).iter().map(|cell| escaped(cell)).collect();
    Rows {
        headers: T::headers(false),
        wide_headers: T::headers(true),
        rows: items.iter().map(|i| GridRow { item: item(i), cells: cells(i, false), wide: cells(i, true) }).collect(),
        finished,
        more: false,
    }
}

/// [`rows`] of the first page of a listing, which says when the API holds more than the page.
fn page_rows<T: Columns>(page: &PageView<T>, finished: bool, item: impl Fn(&T) -> Item) -> Rows {
    Rows { more: page.next.is_some(), ..rows(&page.items, finished, item) }
}

/// The data of the screen `target`.
pub async fn screen(client: &ActorClient, target: &Target) -> anyhow::Result<ScreenData> {
    let limit = Some(LIMIT);
    Ok(match target {
        Target::List { kind, prefix, status } => ScreenData::Grid(match kind {
            Kind::Actors => {
                page_rows(&client.list_actors(prefix, None, limit).await?, false, |a| Item::Actor(a.clone()))
            }
            Kind::Paused => {
                let paused = ActorFilter::prefix(prefix).paused(true);
                page_rows(&client.list_actors(paused, None, limit).await?, false, |a| Item::Actor(a.clone()))
            }
            Kind::Stats => {
                let (stats, types) = tokio::try_join!(client.stats(prefix), client.types())?;
                let registered: BTreeSet<_> = types.into_iter().map(|t| t.name).collect();
                rows(&stats.types, false, |t| {
                    if registered.contains(&t.type_name) {
                        return Item::Type(t.type_name.parse().expect("a served type name parses"));
                    }
                    // No screen of its type to open: its failures, those that this row counts.
                    let of_type = format!("{}/", t.type_name);
                    Item::Failures(if prefix.starts_with(&of_type) { prefix.clone() } else { of_type })
                })
            }
            Kind::Messages => {
                page_rows(&client.list_pending(prefix, None, limit).await?, false, |m| Item::Message(m.id.clone()))
            }
            Kind::Outcomes => {
                let mut query = OutcomesQuery::new().prefix(prefix).newest_first().limit(LIMIT);
                query.status = *status;
                page_rows(&client.outcomes(&query).await?, true, |o| Item::Message(o.id.clone()))
            }
            Kind::Turns => {
                page_rows(&client.turns(None, prefix, None, limit).await?, false, |t| Item::Turn(t.actor.clone()))
            }
            Kind::Nodes => {
                let nodes: Vec<_> =
                    client.nodes().await?.into_iter().filter(|n| n.id.as_str().starts_with(prefix.as_str())).collect();
                rows(&nodes, false, |n| Item::Node(n.id.clone()))
            }
            Kind::Workers => {
                let workers: Vec<_> = client
                    .workers()
                    .await?
                    .into_iter()
                    .filter(|w| w.id.as_str().starts_with(prefix.as_str()))
                    .collect();
                rows(&workers, false, |w| Item::Worker(w.id.clone()))
            }
            Kind::Types => {
                let types: Vec<_> =
                    client.types().await?.into_iter().filter(|t| t.name.starts_with(prefix.as_str())).collect();
                rows(&types, false, |t| Item::Type(t.name.parse().expect("a served type name parses")))
            }
            Kind::Watches => watch_rows(client.watches(None, None, None, limit).await?, prefix),
        }),
        Target::Mailbox(actor) => {
            let page = client.mailbox(actor, None, limit).await?.ok_or_else(|| anyhow!("actor {actor} not found"))?;
            ScreenData::Grid(page_rows(&page, false, |m| Item::Message(m.message.id.clone())))
        }
        Target::Actor(actor) => actor_overview(client, actor).await?,
        Target::Message(id) => {
            let (status, caused) = tokio::try_join!(client.status(id), client.caused_by(id, None, limit))?;
            let status = status.ok_or_else(|| anyhow!("message {id} not found"))?;
            let m = &status.message;
            let overview = Overview {
                subject: Item::Message(id.clone()),
                facts: message_facts(&status),
                panes: vec![("payload".to_owned(), m.payload.clone())],
                pane_follows_selection: false,
                caused_by: m.caused_by.clone(),
                actor: Some(m.to.clone()),
                parent: None,
            };
            let caused = caused.unwrap_or_else(empty);
            ScreenData::Overview(overview, vec![page_rows(&caused, false, |s| Item::Message(s.id.clone()))])
        }
        Target::Node(id) => {
            let detail = client.node(id).await?.ok_or_else(|| anyhow!("node {id} not found"))?;
            let node = &detail.node;
            let started = fact("Started", when(node.started_at));
            let subject = Item::Node(id.clone());
            host_screen(subject, node.status, started, node.last_seen, &node.hosted, None, &detail.turns)
        }
        Target::Worker(id) => {
            let detail = client.worker(id).await?.ok_or_else(|| anyhow!("worker {id} not found"))?;
            let WorkerDetailView { worker, turns } = detail;
            let first_seen = fact("First seen", when(worker.first_seen));
            let subject = Item::Worker(id.clone());
            host_screen(
                subject,
                worker.status,
                first_seen,
                worker.last_seen,
                &worker.hosted,
                worker.about.as_ref(),
                &turns,
            )
        }
        Target::Type(name) => {
            let view = client.get_type(name).await?.ok_or_else(|| anyhow!("type {name} not found"))?;
            let mut panes: Vec<(String, Value)> = vec![("state".to_owned(), view.state.clone())];
            panes.extend(view.messages.iter().map(|(n, s)| (n.clone(), s.clone())));
            let schema_rows = panes
                .iter()
                .enumerate()
                .map(|(i, (n, schema))| {
                    let kind = if i == 0 { "state" } else { "message" };
                    let fields = schema.get("properties").and_then(Value::as_object).map_or(0, |p| p.len()).to_string();
                    let cells = vec![n.clone(), kind.to_owned(), fields];
                    GridRow { item: Item::Schema(n.clone()), wide: cells.clone(), cells }
                })
                .collect();
            let headers = vec!["SCHEMA", "KIND", "FIELDS"];
            let grid = Rows {
                headers: headers.clone(),
                wide_headers: headers,
                rows: schema_rows,
                finished: false,
                more: false,
            };
            let overview = Overview {
                subject: Item::Type(name.clone()),
                facts: vec![
                    fact("Name", &view.name),
                    fact("Messages", view.messages.len().to_string()),
                    Fact { label: "Hash", value: short_hash(&view.hash), tone: Tone::Dim },
                ],
                panes,
                pane_follows_selection: true,
                caused_by: None,
                actor: None,
                parent: None,
            };
            ScreenData::Overview(overview, vec![grid])
        }
        Target::Describe(item) => ScreenData::Describe(describe(client, item).await?),
    })
}

/// The screen of a node or a worker: its facts, with what a worker says about itself, the types it hosts and its turns.
fn host_screen(
    subject: Item,
    status: NodeHealth,
    since: Fact,
    last_seen: Timestamp,
    hosted: &[String],
    about: Option<&WorkerAbout>,
    turns: &[RunningTurnView],
) -> ScreenData {
    let health = wire(&status);
    let about = about.cloned().unwrap_or_default();
    let running = turns.len();
    // On few lines, as a terminal of 24 shows only the first six facts.
    let joined = |parts: &[Option<String>], by: &str| parts.iter().flatten().cloned().collect::<Vec<_>>().join(by);
    let versions = [about.client_version.map(|v| format!("cicada {v}")), about.app_version.map(|v| format!("app {v}"))];
    let said = [
        ("Worker", joined(&[about.label, about.hostname], " on ")),
        ("Runs", joined(&[&[about.runtime][..], &versions].concat(), ", ")),
    ];
    let mut facts = vec![
        Fact { label: "Status", value: format!("● {health}"), tone: theme::status(&health) },
        since,
        fact("Last seen", when(last_seen)),
        fact("Turns", about.concurrency.map_or(running.to_string(), |most| format!("{running} of {most}"))),
    ];
    facts.extend(said.into_iter().filter(|(_, value)| !value.is_empty()).map(|(label, value)| fact(label, value)));
    facts.push(fact("Hosted", format!("{} types", hosted.len())));
    let overview = Overview {
        subject,
        facts,
        panes: vec![("hosted types".to_owned(), json!(hosted))],
        pane_follows_selection: false,
        caused_by: None,
        actor: None,
        parent: None,
    };
    ScreenData::Overview(overview, vec![rows(turns, false, |t| Item::Turn(t.actor.clone()))])
}

/// The page of a listing whose actor or message went away after the screen's first read.
fn empty<T>() -> PageView<T> {
    PageView { items: Vec::new(), next: None }
}

/// The facts of a message on its screen, from its status as the API serves it. The lost claims, like the failures, are
/// a warning when there are any: a message on its way to the claim limit.
pub fn message_facts(status: &MessageStatusView) -> Vec<Fact> {
    let m = &status.message;
    let state = wire(&status.status);
    let count =
        |label, n: u32| Fact { label, value: n.to_string(), tone: if n > 0 { Tone::Warn } else { Tone::Normal } };
    let mut facts = vec![
        Fact { label: "Status", value: format!("● {state}"), tone: theme::status(&state) },
        fact("Type", &m.message_type),
        fact("To", m.to.to_string()),
        fact("From", m.from.as_ref().map_or("outside an actor".to_owned(), ToString::to_string)),
        fact("Caused by", m.caused_by.as_ref().map_or("-".to_owned(), ToString::to_string)),
        fact("Due", when(m.deliver_at)),
        fact("Attempt", m.attempt.to_string()),
        count("Failures", m.failures),
        count("Lost claims", m.lost_claims),
    ];
    facts.extend(m.correlation_id.as_ref().map(|c| fact("Correlation", c)));
    facts.extend(status.last_error.as_ref().map(|e| Fact { label: "Last error", value: e.clone(), tone: Tone::Bad }));
    facts.extend(status.error.as_ref().map(|e| Fact { label: "Error", value: e.clone(), tone: Tone::Bad }));
    facts.extend(status.finished_at.map(|t| fact("Finished", when(t))));
    facts.extend(status.node.as_ref().map(|n| Fact { label: "Node", value: n.clone(), tone: Tone::Info }));
    facts.extend(status.started_at.map(|t| fact("Started", when(t))));
    facts.extend(status.lease_until.map(|t| fact("Lease", when(t))));
    facts.extend(status.retried_by.as_ref().map(|id| fact("Retried by", id.to_string())));
    facts.extend(status.dismissed_at.map(|t| fact("Dismissed", when(t))));
    if !m.headers.is_empty() {
        let headers: Vec<String> = m.headers.iter().map(|(k, v)| format!("{k}={v}")).collect();
        facts.push(fact("Headers", headers.join(", ")));
    }
    facts
}

/// The rows of a page of watches whose target or watcher starts with `prefix`; a row opens its watcher.
pub fn watch_rows(page: PageView<WatchView>, prefix: &str) -> Rows {
    let starts = |text: &str| text.starts_with(prefix);
    let watches: Vec<_> =
        page.items.into_iter().filter(|w| starts(w.target.as_str()) || starts(w.watcher.as_str())).collect();
    Rows { more: page.next.is_some(), ..rows(&watches, false, |w| Item::Actor(w.watcher.clone())) }
}

/// The newest outcomes of `actor`, the newest first and at most [`LIMIT`]. A server before 0.41.0 cannot list one actor:
/// what it lists first by prefix is better than no screen of the actor.
async fn newest_outcomes(client: &ActorClient, actor: &ActorAddress) -> ClientResult<PageView<OutcomeView>> {
    let query = OutcomesQuery::new().newest_first().limit(LIMIT);
    match client.outcomes(&query.clone().address(actor)).await {
        Err(ClientError::Body(_)) => {
            let mut page = client.outcomes(&query.prefix(actor.as_str())).await?;
            page.items.retain(|outcome| outcome.actor == *actor);
            Ok(page)
        }
        answer => answer,
    }
}

async fn actor_overview(client: &ActorClient, actor: &cicada::ActorAddress) -> anyhow::Result<ScreenData> {
    let limit = Some(LIMIT);
    let (view, turn, mailbox, outcomes, children) = tokio::try_join!(
        client.get_actor(actor),
        client.turn(actor),
        client.mailbox(actor, None, limit),
        newest_outcomes(client, actor),
        client.children(actor, None, limit),
    )?;
    let view = view.ok_or_else(|| anyhow!("actor {actor} not found"))?;
    let (mailbox, children) = (mailbox.unwrap_or_else(empty), children.unwrap_or_else(empty));
    Ok(actor_screen(&view, turn.as_ref(), &mailbox, &outcomes, &children))
}

/// The screen of an actor: its facts (the parent among them) and state, and the tabs `mailbox`, `outcomes` and
/// `children`, from the first page of each.
pub fn actor_screen(
    view: &ActorView,
    turn: Option<&RunningTurnView>,
    mailbox: &PageView<MailboxMessageView>,
    outcomes: &PageView<OutcomeView>,
    children: &PageView<ActorAddress>,
) -> ScreenData {
    let turn_fact = match turn {
        Some(t) if t.cancel_requested => {
            Fact { label: "Turn", value: format!("● stopping {} on {}", t.message_id, t.node), tone: Tone::Bad }
        }
        Some(t) => Fact {
            label: "Turn",
            value: format!("● running {} on {}, lease {}", t.message_id, t.node, age(t.lease_until, Utc::now())),
            tone: Tone::Info,
        },
        None => Fact { label: "Turn", value: "idle".to_owned(), tone: Tone::Dim },
    };
    let (mailbox_state, tone) = if view.paused { ("● paused", Tone::Warn) } else { ("● active", Tone::Good) };
    let pending = format!("{}{}", mailbox.items.len(), if mailbox.next.is_some() { "+" } else { "" });
    let parent_fact = match &view.parent {
        Some(parent) => fact("Parent", parent.to_string()),
        None => Fact { label: "Parent", value: "none".to_owned(), tone: Tone::Dim },
    };
    let pin_fact = match &view.pinned_to {
        Some(pin) => fact("Pinned to", pin.to_string()),
        None => Fact { label: "Pinned to", value: "none".to_owned(), tone: Tone::Dim },
    };
    let overview = Overview {
        subject: Item::Actor(view.address.clone()),
        facts: vec![
            fact("Type", &view.type_name),
            parent_fact,
            pin_fact,
            fact("Version", view.version.to_string()),
            fact("Created", when(view.created_at)),
            Fact { label: "Mailbox", value: format!("{mailbox_state}, {pending} pending"), tone },
            turn_fact,
        ],
        panes: vec![("state".to_owned(), view.state.clone())],
        pane_follows_selection: false,
        caused_by: None,
        actor: None,
        parent: view.parent.clone(),
    };
    let tabs = vec![
        page_rows(mailbox, false, |m| Item::Message(m.message.id.clone())),
        page_rows(outcomes, true, |o| Item::Message(o.id.clone())),
        page_rows(children, false, |a| Item::Actor(a.clone())),
    ];
    ScreenData::Overview(overview, tabs)
}

async fn describe(client: &ActorClient, item: &Item) -> anyhow::Result<Value> {
    let value = match item {
        Item::Actor(a) => client.get_actor(a).await?.map(serde_json::to_value),
        Item::Message(id) => client.status(id).await?.map(serde_json::to_value),
        Item::Turn(a) => client.turn(a).await?.map(serde_json::to_value),
        Item::Node(id) => client.node(id).await?.map(serde_json::to_value),
        Item::Worker(id) => client.worker(id).await?.map(serde_json::to_value),
        Item::Type(name) => client.get_type(name).await?.map(serde_json::to_value),
        Item::Failures(_) => bail!("the failures are shown as a list"),
        Item::Schema(_) => bail!("a schema is shown on its type's screen"),
    };
    Ok(value.ok_or_else(|| anyhow!("{} not found", super::app::label(item)))??)
}

/// The header summary; the nodes also when only the counts fail.
pub async fn summary(client: &ActorClient) -> anyhow::Result<Summary> {
    let (stats, nodes) = tokio::join!(client.stats(""), client.nodes());
    Ok(Summary { nodes: nodes?, stats: stats.map_err(|e| operator::error_text(&e.into())) })
}

/// Runs `action`; what it did.
pub async fn act(client: &ActorClient, action: &Action) -> anyhow::Result<String> {
    let found = |done: bool, what: String, text: &str| {
        if done { Ok(format!("{what} {text}")) } else { Err(anyhow!("{what} not found")) }
    };
    match action {
        Action::Delete(Item::Actor(a)) => found(client.delete_actor(a).await?, format!("actor {a}"), "deleted"),
        Action::Delete(Item::Type(name)) => match client.remove_type(name).await? {
            RemoveTypeResult::Removed => Ok(format!("type {name} removed")),
            RemoveTypeResult::Absent => bail!("type {name} not found"),
            RemoveTypeResult::InUse => bail!("type {name} is in use: actors of it exist"),
        },
        Action::Delete(item) => bail!("cannot delete {}", super::app::label(item)),
        Action::StopTurn(a) => found(client.cancel_turn(a).await?, format!("turn on {a}"), "asked to stop"),
        Action::Cancel(id) => match client.cancel(id).await? {
            CancelOutcome::Cancelled => Ok(format!("message {id} cancelled")),
            CancelOutcome::Running => bail!("message {id} is running; stop its turn with ctrl-k"),
            CancelOutcome::AlreadyFinished => bail!("message {id} has already finished"),
            CancelOutcome::NotFound => bail!("message {id} not found"),
        },
        Action::Retry(id) => match client.retry(id).await? {
            Some(receipt) => Ok(format!("message {id} retried as {}", receipt.id)),
            None => bail!("message {id} not found"),
        },
        Action::Pause(a) => found(client.pause_mailbox(a).await?, format!("actor {a}"), "paused"),
        Action::Resume(a) => found(client.resume_mailbox(a).await?, format!("actor {a}"), "resumed"),
        Action::Purge(a) => match client.purge_mailbox(a).await? {
            Some(n) => Ok(format!("{n} messages of actor {a} purged")),
            None => bail!("actor {a} not found"),
        },
        Action::DeliverNow(id) => found(client.deliver_now(id).await?.is_some(), format!("message {id}"), "is due now"),
    }
}

/// `sha256:ece084f9f66e…`; the full hash is in describe.
fn short_hash(hash: &str) -> String {
    match hash.char_indices().nth(19) {
        Some((cut, _)) => format!("{}…", &hash[..cut]),
        None => hash.to_owned(),
    }
}

fn fact(label: &'static str, value: impl Into<String>) -> Fact {
    Fact { label, value: value.into(), tone: Tone::Normal }
}

/// `3m ago · 2026-…` or `in 3m · 2026-…`.
fn when(instant: Timestamp) -> String {
    let short = age(instant, Utc::now());
    let short = if short.starts_with("in ") { short } else { format!("{short} ago") };
    format!("{short} · {}", format_instant(instant))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::extract::Request;
    use axum::middleware::{self, Next};
    use cicada::contract::Contract;
    use cicada::runtime::{
        CreateActorResult, LeaseTurnsResult, RegisterContractResult, SendResult, TurnFailure, TurnReport,
    };
    use cicada::store::{MessageId, NodeId};
    use cicada::{ActorSystem, FailureCause, SendOptions, Store};

    use super::*;

    /// A node that hosts nothing, with the type `order` registered, a client of its API and the queries of the listings
    /// of outcomes it got: messages wait until the test ends them.
    async fn node() -> (ActorSystem, ActorClient, Arc<Mutex<Vec<String>>>) {
        node_that_knows(|_| true).await
    }

    /// [`node`], which drops the parameters of `GET /outcomes` that it does not know, as an older one does.
    async fn node_that_knows(param: fn(&str) -> bool) -> (ActorSystem, ActorClient, Arc<Mutex<Vec<String>>>) {
        let system = ActorSystem::builder(Store::memory()).build();
        let messages = [("Note".to_owned(), json!({}))].into();
        let contract = Contract::new("order".parse().unwrap(), json!({}), messages);
        let registered = system.register_contract(&contract).await.unwrap();
        assert!(matches!(registered, RegisterContractResult::Registered(_)), "{registered:?}");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = ActorClient::new(format!("http://{}", listener.local_addr().unwrap()));
        let reads = Arc::new(Mutex::new(Vec::new()));
        let seen = reads.clone();
        let router =
            cicada_axum::actor_api(system.clone()).layer(middleware::from_fn(move |mut req: Request, next: Next| {
                if req.uri().path() == "/outcomes" {
                    let query = req.uri().query().unwrap_or_default().to_owned();
                    let known: Vec<_> = query.split('&').filter(|p| param(p.split('=').next().unwrap())).collect();
                    *req.uri_mut() = format!("/outcomes?{}", known.join("&")).parse().unwrap();
                    seen.lock().unwrap().push(query);
                }
                next.run(req)
            }));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        (system, client, reads)
    }

    async fn order(system: &ActorSystem, key: &str) -> ActorAddress {
        let address = ActorAddress::parse(&format!("order/{key}")).unwrap();
        assert_eq!(system.create_actor(&address, json!({})).await.unwrap(), CreateActorResult::Created);
        address
    }

    async fn send(system: &ActorSystem, to: &ActorAddress) -> MessageId {
        match system.send_message(to, "Note", json!({}), SendOptions::new()).await.unwrap() {
            SendResult::Accepted(receipt) => receipt.id,
            other => panic!("{other:?}"),
        }
    }

    /// Gives `actor` `count` outcomes at one time.
    async fn purge(system: &ActorSystem, actor: &ActorAddress, count: usize) {
        for _ in 0..count {
            send(system, actor).await;
        }
        assert_eq!(system.purge_mailbox(actor).await.unwrap(), Some(count as u64));
    }

    /// Gives `actor` an outcome of its own time.
    async fn cancel(system: &ActorSystem, actor: &ActorAddress) -> Item {
        let id = send(system, actor).await;
        system.cancel(&id).await.unwrap();
        Item::Message(id)
    }

    async fn outcomes_tab(client: &ActorClient, actor: &ActorAddress) -> Rows {
        match screen(client, &Target::Actor(actor.clone())).await.unwrap() {
            ScreenData::Overview(_, mut tabs) => tabs.remove(1),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn an_actor_with_more_outcomes_than_a_page_shows_its_newest_at_the_top() {
        let (system, client, _) = node().await;
        let busy = order(&system, "7").await;
        purge(&system, &busy, LIMIT).await;
        let newest = cancel(&system, &busy).await;

        let shown = outcomes_tab(&client, &busy).await;
        assert_eq!((shown.rows.len(), shown.more), (LIMIT, true));
        assert_eq!(shown.rows[0].item, newest);

        let all = Target::List { kind: Kind::Outcomes, prefix: String::new(), status: None };
        let ScreenData::Grid(list) = screen(&client, &all).await.unwrap() else { panic!("a list") };
        assert_eq!((list.rows.len(), list.more), (LIMIT, true));
        assert_eq!(list.rows[0].item, newest);
    }

    /// The lists of actors, messages and the mailbox stop at the limit like that of the outcomes, and say so.
    #[tokio::test]
    async fn a_listing_that_stops_at_the_limit_says_that_there_are_more() {
        let (system, client, _) = node().await;
        let busy = order(&system, "0").await;
        for i in 1..LIMIT {
            order(&system, &i.to_string()).await;
        }
        for _ in 0..LIMIT {
            send(&system, &busy).await;
        }
        let list = |kind| Target::List { kind, prefix: String::new(), status: None };
        let targets = [list(Kind::Actors), list(Kind::Messages), Target::Mailbox(busy.clone())];
        for (more, target) in [false, true].into_iter().flat_map(|more| targets.iter().map(move |t| (more, t))) {
            if more && *target == targets[0] {
                order(&system, "one-more").await;
                send(&system, &busy).await;
            }
            let ScreenData::Grid(shown) = screen(&client, target).await.unwrap() else { panic!("a list") };
            assert_eq!((shown.rows.len(), shown.more), (LIMIT, more), "{target:?}");
            let ScreenData::Overview(actor, tabs) = screen(&client, &Target::Actor(busy.clone())).await.unwrap() else {
                panic!("an overview")
            };
            let pending = if more { "1000+ pending" } else { "1000 pending" };
            assert!(actor.facts.iter().any(|fact| fact.value.ends_with(pending)), "{:?}", actor.facts);
            assert_eq!(tabs[0].more, more, "the mailbox tab");
        }
    }

    /// `:paused` lists the paused actors alone, and `:stats` the counts of each type; Enter opens the actor or the
    /// type.
    #[tokio::test]
    async fn the_paused_actors_and_the_counts_per_type_are_listed() {
        let (system, client, _) = node().await;
        let (paused, _) = (order(&system, "7").await, order(&system, "71").await);
        system.pause_mailbox(&paused).await.unwrap();
        let list = async |kind, prefix: &str| {
            let target = Target::List { kind, prefix: prefix.into(), status: None };
            let ScreenData::Grid(rows) = screen(&client, &target).await.unwrap() else { panic!("a list") };
            rows.rows.into_iter().map(|row| (row.item, row.cells)).collect::<Vec<_>>()
        };
        let shown = list(Kind::Paused, "").await;
        assert_eq!(shown.iter().map(|(item, _)| item).collect::<Vec<_>>(), [&Item::Actor(paused.clone())]);
        assert!(list(Kind::Paused, "order/71").await.is_empty());
        let (item, cells) = list(Kind::Stats, "").await.remove(0);
        assert_eq!(
            (item, &cells[..3]),
            (Item::Type("order".parse().unwrap()), &["order", "2", "1"].map(String::from)[..])
        );
        assert!(list(Kind::Stats, "other/").await.is_empty());
    }

    /// A type that is no longer registered has no screen, so its row in `:stats` stands for the failures it counts.
    #[tokio::test]
    async fn the_counts_of_a_type_that_is_no_longer_registered_open_its_failures() {
        let (system, client, _) = node().await;
        let types = [("order".parse().unwrap(), system.types().await.unwrap()[0].definition.contract_hash.clone())];
        let actor = order(&system, "7").await;
        let message = send(&system, &actor).await;
        let owner = NodeId::new("w").unwrap();
        let LeaseTurnsResult::Leased(leases) = system.lease_turns(&owner, &types.into(), 1).await.unwrap() else {
            panic!("a lease")
        };
        let failure =
            TurnFailure { cause: FailureCause::Handler, retryable: false, reason: "boom".into(), default_retry: None };
        system.complete_turn(&actor, leases[0].epoch, &message, TurnReport::Failed(failure)).await.unwrap();
        system.delete_actor(&actor).await.unwrap();
        let removed = system.remove_type(&"order".parse().unwrap()).await.unwrap();
        assert_eq!(removed, RemoveTypeResult::Removed);

        for (prefix, opened) in [("", "order/"), ("order/7", "order/7")] {
            let target = Target::List { kind: Kind::Stats, prefix: prefix.into(), status: None };
            let ScreenData::Grid(counts) = screen(&client, &target).await.unwrap() else { panic!("a list") };
            assert_eq!(counts.rows[0].item, Item::Failures(opened.into()));
            let status = Some(cicada::store::OutcomeStatus::Failed);
            let failures = Target::List { kind: Kind::Outcomes, prefix: opened.into(), status };
            let ScreenData::Grid(failures) = screen(&client, &failures).await.unwrap() else { panic!("a list") };
            assert_eq!(failures.rows.iter().map(|r| &r.item).collect::<Vec<_>>(), [&Item::Message(message.clone())]);
        }
    }

    /// Against a server that lacks the counts per type the header keeps the nodes.
    #[tokio::test]
    async fn the_header_keeps_the_nodes_when_only_the_counts_fail() {
        let router = axum::Router::new()
            .route("/nodes", axum::routing::get(async || axum::Json(json!({"items": []}))))
            .route("/stats", axum::routing::get(async || axum::Json(json!({"actors": 1, "pending": 0, "failed": 0}))));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = ActorClient::new(format!("http://{}", listener.local_addr().unwrap()));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let shown = summary(&client).await.unwrap();
        assert!(shown.nodes.is_empty() && shown.stats.is_err(), "{shown:?}");
    }

    /// The first page of `GET /turns` names a next one: what it holds is not all.
    #[tokio::test]
    async fn a_page_of_turns_with_a_next_one_says_that_there_are_more() {
        let router = axum::Router::new().fallback(async || axum::Json(json!({"items": [], "next": "after"})));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = ActorClient::new(format!("http://{}", listener.local_addr().unwrap()));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let turns = Target::List { kind: Kind::Turns, prefix: String::new(), status: None };
        let ScreenData::Grid(shown) = screen(&client, &turns).await.unwrap() else { panic!("a list") };
        assert!(shown.more);
    }

    /// `order/71` starts with `order/7`, and has more outcomes than a page, all newer.
    #[tokio::test]
    async fn a_quiet_actor_beside_a_busy_one_with_a_longer_key_shows_its_outcomes_after_one_read() {
        let (system, client, reads) = node().await;
        let (quiet, longer) = (order(&system, "7").await, order(&system, "71").await);
        let first = cancel(&system, &quiet).await;
        let second = cancel(&system, &quiet).await;
        purge(&system, &longer, LIMIT + 1).await;

        let shown = outcomes_tab(&client, &quiet).await;
        assert_eq!(shown.rows.iter().map(|row| &row.item).collect::<Vec<_>>(), [&second, &first]);
        assert!(!shown.more);
        assert_eq!(reads.lock().unwrap().len(), 1, "{reads:?}");
    }

    /// The workers beside the nodes: the list, narrowed by a prefix, and the screen of one with its turn, and as YAML.
    #[tokio::test]
    async fn the_workers_are_listed_and_one_opens_with_its_turn() {
        let (system, client, _) = node().await;
        let message = send(&system, &order(&system, "7").await).await;
        let hash = system.types().await.unwrap()[0].definition.contract_hash.clone();
        let types = [("order".parse().unwrap(), hash)].into();
        let (busy, idle) = (NodeId::new("busy-1").unwrap(), NodeId::new("idle-1").unwrap());
        for owner in [&busy, &idle] {
            let about = WorkerAbout {
                label: Some("scans".into()),
                hostname: Some("vm-1".into()),
                runtime: Some("rust".into()),
                client_version: Some("0.42.0".into()),
                app_version: Some("2.1".into()),
                concurrency: Some(4),
            };
            system.lease_turns_about(owner, &types, 1, Some(&about)).await.unwrap();
        }
        // The rows are written beside the answers.
        while client.workers().await.unwrap().len() < 2 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }

        let list = async |prefix: &str| {
            let target = Target::List { kind: Kind::Workers, prefix: prefix.into(), status: None };
            let ScreenData::Grid(rows) = screen(&client, &target).await.unwrap() else { panic!("a list") };
            rows.rows.into_iter().map(|row| (row.item, row.cells[1..5].join(" "))).collect::<Vec<_>>()
        };
        let row = |id: &NodeId, cells: &str| (Item::Worker(id.clone()), cells.to_owned());
        assert_eq!(list("").await, [row(&busy, "scans vm-1 alive 1"), row(&idle, "scans vm-1 alive 0")]);
        assert_eq!(list("idle").await, [row(&idle, "scans vm-1 alive 0")]);

        let ScreenData::Overview(overview, tabs) = screen(&client, &Target::Worker(busy.clone())).await.unwrap() else {
            panic!("an overview")
        };
        assert_eq!(overview.subject, Item::Worker(busy.clone()));
        assert_eq!(overview.facts[0].value, "● alive");
        let said: Vec<_> = overview.facts[3..6].iter().map(|f| (f.label, f.value.as_str())).collect();
        assert_eq!(said, [("Turns", "1 of 4"), ("Worker", "scans on vm-1"), ("Runs", "rust, cicada 0.42.0, app 2.1")]);
        assert_eq!(overview.panes, [("hosted types".to_owned(), json!(["order"]))]);
        assert_eq!(tabs[0].rows.len(), 1);
        assert_eq!(tabs[0].rows[0].item, Item::Turn(ActorAddress::parse("order/7").unwrap()));

        let described = describe(&client, &Item::Worker(busy)).await.unwrap();
        assert_eq!((&described["id"], &described["turns"][0]["messageId"]), (&json!("busy-1"), &json!(message)));
        let absent = screen(&client, &Target::Worker(NodeId::new("ghost").unwrap())).await.unwrap_err();
        assert_eq!(absent.to_string(), "worker ghost not found");
    }

    /// A server before 0.41.0 knows neither `address` nor `order`. The screen still opens, with the actor's outcomes
    /// among the oldest of its prefix.
    #[tokio::test]
    async fn an_actor_on_an_older_server_shows_its_outcomes_too() {
        let (system, client, _) = node_that_knows(|param| !matches!(param, "address" | "order")).await;
        let (quiet, longer) = (order(&system, "7").await, order(&system, "71").await);
        let first = cancel(&system, &quiet).await;
        cancel(&system, &longer).await;
        let second = cancel(&system, &quiet).await;

        let shown = outcomes_tab(&client, &quiet).await;
        assert_eq!(shown.rows.iter().map(|row| &row.item).collect::<Vec<_>>(), [&first, &second]);
    }
}
