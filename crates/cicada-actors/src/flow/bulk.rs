//! Cancelling and retrying many flow runs in one call (ADR 0136): the runs at given addresses, or those that a filter
//! finds in the projection [`FlowRuns`](crate::FlowRuns). Each run gets a message whose id says what it is for, so a
//! repeat of the call sends no second one.

use std::collections::{BTreeMap, BTreeSet};

use aide::axum::ApiRouter;
use aide::axum::routing::post_with;
use axum::Json;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use cicada::api::flows::{BulkCancelFlowRunsRequest, BulkFlowRunsResponse, BulkRetryFlowRunsRequest, FlowRunStatus};
use cicada::contract::canonical_sha256;
use cicada::runtime::{ActorSystem, BULK_LIMIT, BULK_TIME};
use cicada::store::{EndedWake, MessageId, MessageStatus, NextTurnOf, OutcomeStatus, StoreError};
use cicada::time::{Timestamp, format_instant};
use cicada::{ActorAddress, ActorFilter, OpError, SendOptions};
use cicada_axum::support::{self, ApiError, ApiProblem, described, json, matching, run};
use cicada_axum::{MAX_PAGE_SIZE, Scope};
use futures::future::join_all;
use serde_json::json;
use tokio::time::Instant;

use super::list::{Ended, LIST, failed, may_be_stuck, next_turns};
use super::routes::{MAX_BODY, move_on, send};
use super::{FlowMsg, FlowStatus, is_flow, look};
use crate::flow_runs::FlowRuns;

/// How many runs are read at the same time.
const READS: usize = 8;

/// How many states one read holds in memory, of which only the age of the run is kept.
const STATES: usize = 100;

/// Both take an `operator` token: one call reaches the runs of every flow.
pub(super) fn routes() -> ApiRouter<ActorSystem> {
    const LIVE: &str = "Repeat the call until more is false. After 5 seconds it stops at the next run that it could \
                        ask, with more: true, once it has asked one. Runs that it skips do not stop it, so a call that \
                        finds few can take longer. Without the list the filter is a 404 no-such-projection; runs need \
                        no list. complete is false while the node still builds the list, and a filter then misses the \
                        runs that are not in it yet. Not one transaction: a call that fails half way keeps what it \
                        did, and repeating it goes on.";
    const FAILED: &str = "A cancel that failed left the run as it was, such as when the code cannot read its saved \
                          input. A filter then skips the run, so that repeating the call comes to an end. Once the \
                          code is mended, retry the failed messages, or name the run in runs, which always asks it \
                          again. A filter does so too once the run has taken another turn.";
    const ENDS: &str = "Give endedUntil, such as the time at which you looked: a run that fails again is a failed run \
                        again, so without it repeating the call may never end while the cause is not mended. That is \
                        also so for stuck runs and for runs by address, which take no such time.";
    ApiRouter::new()
        .api_route(
            "/flows/bulk-cancel",
            post_with(cancel, |op| {
                described(
                    op,
                    &[Scope::Operator],
                    "bulkCancelFlowRuns",
                    "Asks runs to stop, by address or by filter, at most 1000 per call: each cleans up and is then \
                     cancelled. Runs that have ended or are being cancelled are skipped, and a repeat does not ask a \
                     run twice.",
                )
                .description(&format!("{FAILED} {LIVE}"))
                .input::<Json<BulkCancelFlowRunsRequest>>()
                .response_with::<200, Json<BulkFlowRunsResponse>, _>(|r| {
                    r.description("How many runs were asked to stop, and whether one more could be.")
                })
            }),
        )
        .api_route(
            "/flows/bulk-retry",
            post_with(retry, |op| {
                described(
                    op,
                    &[Scope::Operator],
                    "bulkRetryFlowRuns",
                    "Runs failed runs again from where each failed, or moves stuck runs on, by address or by filter, \
                     at most 1000 per call. Runs that cannot be retried are skipped, and a repeat does not retry a run \
                     twice.",
                )
                .description(&format!("{ENDS} {LIVE}"))
                .input::<Json<BulkRetryFlowRunsRequest>>()
                .response_with::<200, Json<BulkFlowRunsResponse>, _>(|r| {
                    r.description("How many runs were asked to go on, and whether one more could be.")
                })
            }),
        )
}

async fn cancel(State(system): State<ActorSystem>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let request: BulkCancelFlowRunsRequest = support::body(req, MAX_BODY).await?.unwrap_or_default();
        let BulkCancelFlowRunsRequest { runs, prefix, labels, stuck } = request;
        let only_stuck = stuck.unwrap_or(false);
        let selection = selection(runs, prefix, labels, Ended::default(), only_stuck)?;
        let call = Call::new(&system, Verb::Cancel, only_stuck.then_some(true), Ended::default());
        Ok(json(StatusCode::OK, &call.act_on(selection).await?))
    })
    .await
}

async fn retry(State(system): State<ActorSystem>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let request: BulkRetryFlowRunsRequest = support::body(req, MAX_BODY).await?.unwrap_or_default();
        let BulkRetryFlowRunsRequest { runs, prefix, labels, ended_since, ended_until, stuck } = request;
        let only_stuck = stuck.unwrap_or(false);
        let ended = Ended::new(ended_since, ended_until, only_stuck)?;
        let selection = selection(runs, prefix, labels, ended, only_stuck)?;
        // A filter is for one of the two kinds, and addresses may be of both.
        let stuck = matches!(selection, Selection::Filter(_)).then_some(only_stuck);
        Ok(json(StatusCode::OK, &Call::new(&system, Verb::Retry, stuck, ended).act_on(selection).await?))
    })
    .await
}

/// Which runs a call takes.
enum Selection {
    Runs(Vec<ActorAddress>),
    /// Those of the list that the filter takes.
    Filter(ActorFilter),
}

/// The one form that a body gives. `stuck` alone is no filter: it would take every flow by accident.
fn selection(
    runs: Option<Vec<ActorAddress>>,
    prefix: Option<String>,
    labels: BTreeMap<String, String>,
    ended: Ended,
    stuck: bool,
) -> Result<Selection, ApiProblem> {
    let filtered = prefix.is_some() || !labels.is_empty() || ended.is_set();
    let why = match runs {
        Some(_) if filtered || stuck => "Give either runs or a filter, not both".to_owned(),
        Some(runs) if runs.len() > BULK_LIMIT => format!("At most {BULK_LIMIT} runs per call, got {}", runs.len()),
        Some(runs) => return Ok(Selection::Runs(runs)),
        None if !filtered => {
            "Give either runs or a filter, such as a prefix; an empty prefix is every run, and stuck alone is no filter"
                .to_owned()
        }
        None => {
            let mut filter = ActorFilter::prefix(prefix.unwrap_or_default());
            filter.labels = labels;
            return Ok(Selection::Filter(filter));
        }
    };
    Err(ApiProblem::bad_request(why))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verb {
    Cancel,
    Retry,
}

/// What to send to a run.
enum Act {
    /// This message, under an id of its own for the run as it is.
    Send(FlowMsg, MessageId),
    /// The last message of a stuck run again, whose outcome then says that it was retried: that is what a repeat sees.
    Again(EndedWake),
}

/// One bulk call on its way.
struct Call<'a> {
    system: &'a ActorSystem,
    verb: Verb,
    /// Only the runs that are stuck, or only those that are not; `None` for both.
    stuck: Option<bool>,
    /// Only the runs that ended then.
    ended: Ended,
    /// Whether a filter chose the runs, and not the caller by address.
    by_filter: bool,
    /// When the call stops, so that its caller gets an answer.
    stop: Instant,
    did: BulkFlowRunsResponse,
}

/// The order in which a call asks the runs. A retry takes the newest runs first, as the list shows them, and so a child
/// before its parent, which then waits for the retry of the child. A cancel takes the oldest first: a parent whose
/// child was cancelled before it would take that as the answer of the child and go on.
impl<'a> Call<'a> {
    fn new(system: &'a ActorSystem, verb: Verb, stuck: Option<bool>, ended: Ended) -> Self {
        let did = BulkFlowRunsResponse { affected: 0, more: false, complete: true };
        Self { system, verb, stuck, ended, by_filter: false, stop: Instant::now() + BULK_TIME, did }
    }

    async fn act_on(mut self, selection: Selection) -> Result<BulkFlowRunsResponse, ApiError> {
        match selection {
            Selection::Runs(runs) => self.act_on_runs(runs).await?,
            Selection::Filter(filter) => self.act_on_matches(&filter).await?,
        }
        Ok(self.did)
    }

    async fn act_on_runs(&mut self, runs: Vec<ActorAddress>) -> Result<(), ApiError> {
        let types = self.system.types().await?;
        let flows: BTreeSet<_> = types.iter().filter(|t| is_flow(&t.contract)).map(|t| t.name()).collect();
        let runs: BTreeSet<_> = runs.into_iter().filter(|run| flows.contains(run.type_name())).collect();
        let mut found = Vec::new();
        for some in Vec::from_iter(runs).chunks(STATES) {
            found.extend(self.system.get_actors(some).await?.into_iter().map(|run| (run.created_at, run.address)));
        }
        self.ask(self.in_order(found)).await
    }

    /// The runs by their creation. The list orders by it too, but in whole milliseconds.
    fn in_order(&self, mut found: Vec<(Timestamp, ActorAddress)>) -> Vec<ActorAddress> {
        found.sort();
        if self.verb == Verb::Retry {
            found.reverse();
        }
        found.into_iter().map(|(_, run)| run).collect()
    }

    /// Walks the list until it is over or the call is full.
    async fn act_on_matches(&mut self, filter: &ActorFilter) -> Result<(), ApiError> {
        self.by_filter = true;
        let only_stuck = self.stuck == Some(true);
        let mut query = matching::<FlowRuns>(self.system, LIST, filter, Vec::new())?.limit(MAX_PAGE_SIZE);
        query = match self.verb {
            Verb::Cancel => query.filter("status", FlowRunStatus::Running.name()),
            Verb::Retry if only_stuck => query.filter("phase", "active").descending(),
            Verb::Retry => query.filter("status", FlowRunStatus::Failed.name()).descending(),
        };
        loop {
            let mut page = query.page().await.map_err(failed)?;
            self.did.complete &= page.complete;
            if only_stuck {
                let turns = next_turns(self.system, page.items.iter()).await?;
                page.items.retain(|item| turns.get(&item.source).is_some_and(|turn| may_be_stuck(&item.row, turn)));
            }
            // What the list knows already saves a read of the run. A run that cannot be retried stays so.
            page.items.retain(|item| item.row.not_retryable.is_none() && self.ended.takes(item.row.ended_at));
            let found = page.items.into_iter().map(|item| (item.row.started_at, item.source));
            self.ask(self.in_order(found.collect())).await?;
            match page.next {
                Some(next) if !self.did.more => query = query.after(next),
                _ => return Ok(()),
            }
        }
    }

    /// Asks `runs`, and stops with `more` at the first one that it could ask when the call is full or out of time.
    async fn ask(&mut self, runs: Vec<ActorAddress>) -> Result<(), ApiError> {
        // One read tells which of them have the message before them already. What a stuck run waits for is another one.
        let mut asked = BTreeMap::new();
        if self.stuck != Some(true) {
            let wakes: &[&str] = if self.verb == Verb::Cancel { &["Cancel"] } else { &["Retry"] };
            let of = |run: &ActorAddress| NextTurnOf { actor: run.clone(), wakes, ends: &[] };
            asked = self.system.next_turns(&runs.iter().map(of).collect::<Vec<_>>()).await?;
        }
        let runs: Vec<_> = runs.iter().filter(|run| asked.get(run).is_none_or(|turn| turn.wake.is_none())).collect();
        for runs in runs.chunks(READS) {
            let plans = join_all(runs.iter().map(|run| self.plan(run))).await;
            // The messages go one after the other: their order counts.
            for (run, plan) in runs.iter().zip(plans) {
                let Some(act) = or_skip(run, plan)? else { continue };
                // Each call asks at least one, so that repeating it comes to an end. Runs that it skips do not count.
                let late = self.did.affected > 0 && Instant::now() >= self.stop;
                if late || self.did.affected == BULK_LIMIT as u64 {
                    self.did.more = true;
                    return Ok(());
                }
                if or_skip(run, self.perform(run, act).await)?.is_some() {
                    self.did.affected += 1;
                }
            }
        }
        Ok(())
    }

    /// What the call does to the run at `address` as it is now; `None` for one that it skips.
    async fn plan(&self, address: &ActorAddress) -> Result<Option<Act>, ApiError> {
        let Some(run) = self.system.get_actor(address).await? else { return Ok(None) };
        let (run, state, turn) = look::look(self.system, run).await?;
        let Some(turn) = turn else { return Ok(None) };
        let stuck = look::stuck(&state, run.version, &turn).is_some();
        // The run may have ended once more since the list had it.
        if self.stuck.is_some_and(|wanted| wanted != stuck) || !self.ended.takes(state.ended_at) {
            return Ok(None);
        }
        let message = match self.verb {
            Verb::Cancel if state.status == FlowStatus::Running => FlowMsg::Cancel,
            Verb::Retry if stuck => match turn.ended.filter(|last| last.status != OutcomeStatus::Done) {
                Some(last) => return Ok(Some(Act::Again(last))),
                None => FlowMsg::Continue,
            },
            Verb::Retry if state.retry_refusal(address).is_none() => FlowMsg::Retry,
            _ => return Ok(None),
        };
        // A stuck run keeps its number of retries, so the message that it lost tells one such end from the next.
        let (what, armed) = match message {
            FlowMsg::Cancel => ("cancel", None),
            FlowMsg::Retry => ("retry", None),
            _ => ("continue", state.armed),
        };
        let key = json!([what, address, format_instant(run.created_at), state.retries, armed]);
        // Asking once more after a failure is for a filter to stop some time, or repeating the call would have no end.
        // A failed retry counts as one more end of the run. A failed `Cancel` stands until the run takes another turn.
        let last_turn = run.last_turn_at;
        let stands = |failed_at: Timestamp| match self.verb {
            Verb::Cancel => self.by_filter && last_turn.is_none_or(|at| at <= failed_at),
            Verb::Retry => self.ended.until.is_some_and(|until| failed_at >= until),
        };
        Ok(free_id(self.system, &key, stands).await?.map(|id| Act::Send(message, id)))
    }

    /// Sends the message; `None` when another call was first.
    async fn perform(&self, run: &ActorAddress, act: Act) -> Result<Option<()>, ApiError> {
        Ok(match act {
            Act::Send(message, id) => {
                let options = SendOptions { id: Some(id), ..SendOptions::new() };
                let (status, _) = send(self.system, run, &message, options).await?;
                (status == StatusCode::ACCEPTED).then_some(())
            }
            Act::Again(last) => move_on(self.system, run, Some(last)).await?.map(drop),
        })
    }
}

/// The id of the message for `key`, which says what it is for; `None` when that message waits or was handled. One that
/// failed, was cancelled or was purged had no effect, so the id after it holds its own: the same for every caller, and
/// free. The copy that an operator's retry sent of it counts in its place. A failure that `stands`, by its time, gets
/// no message after it.
async fn free_id(
    system: &ActorSystem,
    key: &serde_json::Value,
    stands: impl Fn(Timestamp) -> bool,
) -> Result<Option<MessageId>, ApiError> {
    let mut after: Option<MessageId> = None;
    loop {
        let id = MessageId::new(format!("flow-bulk:{}", canonical_sha256(&json!([key, after]))));
        let id = id.expect("a hash is an id");
        let mut last = id.clone();
        loop {
            match system.status(&last).await? {
                None if last == id => return Ok(Some(id)),
                // The copy is no longer kept.
                None => break,
                Some(MessageStatus::Finished(ended)) if ended.status != OutcomeStatus::Done => match ended.retried_by {
                    Some(copy) => last = copy,
                    None if ended.status == OutcomeStatus::Failed && stands(ended.finished_at) => return Ok(None),
                    None => break,
                },
                Some(_) => return Ok(None),
            }
        }
        after = Some(last);
    }
}

/// `result`, or `None` for a problem of the one `run`, such as a state that is no flow's: the others still get theirs.
fn or_skip<T>(run: &ActorAddress, result: Result<Option<T>, ApiError>) -> Result<Option<T>, ApiError> {
    match result {
        Err(ApiError::Problem(_)) => Ok(None),
        Err(ApiError::Op(OpError::Store(StoreError::Corrupt(why)))) => {
            tracing::warn!("A bulk call skips the flow run {run}: {why}");
            Ok(None)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use cicada::CreateOptions;
    use cicada::prelude::*;
    use cicada::runtime::CreateActorResult;
    use cicada_test::TestActors;

    use super::*;
    use crate::{Flow, FlowActor, FlowRun, Step};

    struct Echo;

    impl Flow for Echo {
        const TYPE: &'static str = "test.echo";
        type Input = String;
        type Output = String;

        async fn run(&self, _step: &mut Step, text: String) -> Result<String, HandlerError> {
            Ok(text)
        }
    }

    /// A call that is out of time asks one run and says that more are left, so repeating it comes to an end.
    #[tokio::test(start_paused = true)]
    async fn a_call_out_of_time_asks_one_run_and_says_whether_more_are_left() {
        let test =
            TestActors::builder().with(|node| node.host(FlowActor::new(Echo)).project(FlowRuns)).build().await.unwrap();
        let system = test.system();
        let runs: Vec<_> = (0..6).map(|n| FlowRun::<Echo>::named(format!("r{n}")).address().unwrap()).collect();
        for run in &runs {
            let state = json!({"input": "hi", "status": "failed", "failure": "x", "mainFailed": true});
            let created = system.create_actor_with(run, state, CreateOptions::new()).await.unwrap();
            assert!(matches!(created, CreateActorResult::Created));
        }
        test.run_until_idle().await;
        let ask = async |selection: Selection, time: Duration| {
            let mut call = Call::new(system, Verb::Retry, None, Ended::default());
            assert_eq!(call.stop - Instant::now(), BULK_TIME);
            call.stop = Instant::now() + time;
            let did = call.act_on(selection).await.unwrap_or_else(|_| panic!("the call failed"));
            (did.affected, did.more)
        };
        let addresses = || Selection::Runs(runs[..3].to_vec());
        let matches = || Selection::Filter(ActorFilter::prefix("test.echo/"));
        for (selection, more) in [(addresses(), true), (addresses(), true), (addresses(), false), (matches(), true)] {
            assert_eq!(ask(selection, Duration::ZERO).await, (1, more));
        }
        assert_eq!(ask(matches(), Duration::from_secs(1)).await, (2, false));
        assert_eq!(ask(matches(), Duration::ZERO).await, (0, false));
    }
}
