//! The list of flow runs over HTTP (ADR 0128): the pages and the counts of the projection [`FlowRuns`], and the types
//! that are flows.

use std::collections::{BTreeMap, HashMap};

use aide::axum::ApiRouter;
use aide::axum::routing::get_with;
use axum::Json;
use axum::extract::{Query, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use cicada::ActorAddress;
use cicada::api::flows::{
    FlowRunPage, FlowRunStatus, FlowRunView, FlowStatsView, FlowStatusCounts, FlowTypeListView, FlowTypeStatsView,
    FlowTypeView,
};
use cicada::projection::{ProjectedRow, Projection, RowsError, RowsQuery};
use cicada::runtime::ActorSystem;
use cicada::schema::property_schema;
use cicada::store::NextTurn;
use cicada::time::Timestamp;
use cicada_axum::support::{self, ApiError, ApiProblem, Params, described, json, listed, paged, rows_failed, run};
use cicada_axum::{MAX_PAGE_SIZE, Scope};
use schemars::JsonSchema;
use serde_json::Value;

use super::look::Standing;
use super::routes::state;
use super::{is_flow, look};
use crate::flow_runs::{FlowRunRow, FlowRuns};

/// What the list holds, and the line of a host that adds it.
pub(super) const LIST: (&str, &str) = ("flow runs", ".project(cicada_actors::FlowRuns)");

#[allow(dead_code)]
#[derive(JsonSchema)]
#[serde(rename_all = "camelCase")]
struct FlowRunsQuery {
    /// Only runs of this flow type. Repeat it for more, at most 100: a run of any of them.
    r#type: Option<Vec<String>>,
    /// A prefix of the run's address: `flows.onboarding/` is one flow, `flows.onboarding/user-4` a key prefix. Every
    /// flow by default.
    prefix: Option<String>,
    /// A label the run must have, `name=value`, split at the first `=`, so a value may hold `=`. Repeat it for more:
    /// the run must have all of them. At most 16, each name once.
    label: Option<Vec<String>>,
    /// Only runs that a turn of this actor created as children, by its address, such as a parent run.
    parent: Option<String>,
    /// Only runs of this status. Repeat it for more: a run of any of them. All by default.
    status: Option<Vec<FlowRunStatus>>,
    /// Only runs that started at or after this instant, in whole milliseconds.
    started_since: Option<Timestamp>,
    /// Only runs that started before this instant, in whole milliseconds.
    started_until: Option<Timestamp>,
    /// Only runs that ended at or after this instant: the recent failures, also of runs that started long ago.
    ended_since: Option<Timestamp>,
    /// Only runs that ended before this instant.
    ended_until: Option<Timestamp>,
    /// `true`: only runs that have not ended and will not go on by themselves; see `stuck` of a run. Not with
    /// `endedSince` or `endedUntil`. False by default: every run.
    stuck: Option<bool>,
    /// `desc` (by default) for the runs that started last first, or `asc` for the oldest first.
    order: Option<String>,
    /// The `next` of the previous page, read with the same filters and order.
    cursor: Option<String>,
    /// Items per page, 1 to 1000; 100 by default.
    limit: Option<u32>,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
#[serde(rename_all = "camelCase")]
struct FlowStatsQuery {
    /// Only runs of this flow type. Repeat it for more, at most 100: a run of any of them.
    r#type: Option<Vec<String>>,
    /// A prefix of the run's address: `flows.onboarding/` is one flow, `flows.onboarding/user-4` a key prefix. Every
    /// flow by default.
    prefix: Option<String>,
    /// A label the run must have, `name=value`, split at the first `=`, so a value may hold `=`. Repeat it for more:
    /// the run must have all of them. At most 16, each name once.
    label: Option<Vec<String>>,
    /// Only runs that started at or after this instant, in whole milliseconds.
    started_since: Option<Timestamp>,
    /// Only runs that started before this instant, in whole milliseconds.
    started_until: Option<Timestamp>,
}

/// When a run ended: at or after `since`, and before `until`. Without both it is any run, also one that has not ended.
#[derive(Clone, Copy, Default)]
pub(super) struct Ended {
    since: Option<Timestamp>,
    pub(super) until: Option<Timestamp>,
}

impl Ended {
    /// A stuck run has not ended, so `stuck` goes with neither.
    pub(super) fn new(since: Option<Timestamp>, until: Option<Timestamp>, stuck: bool) -> Result<Self, ApiProblem> {
        let ended = Self { since, until };
        if stuck && ended.is_set() {
            let name = if since.is_some() { "endedSince" } else { "endedUntil" };
            let why = format!("stuck and {name} exclude each other: a stuck run has not ended");
            return Err(ApiProblem::bad_request(why));
        }
        Ok(ended)
    }

    pub(super) fn is_set(self) -> bool {
        self.since.is_some() || self.until.is_some()
    }

    pub(super) fn takes(self, ended_at: Option<Timestamp>) -> bool {
        let inside = |at| self.since.is_none_or(|since| at >= since) && self.until.is_none_or(|until| at < until);
        !self.is_set() || ended_at.is_some_and(inside)
    }
}

/// The two lists take a `read` token, and the types a `worker` token too, as `GET /types` does.
pub(super) fn routes() -> ApiRouter<ActorSystem> {
    ApiRouter::new()
        .api_route(
            "/flows",
            get_with(list, |op| {
                described(
                    op,
                    &[Scope::Read],
                    "listFlowRuns",
                    "Runs of every flow, newest first by their start, without their output. The list is the projection \
                     cicada.flow-runs, so a run can be a moment behind; a page can be short, or empty, while next is \
                     not null. 404 no-such-projection when the serving node does not keep the list. 409 \
                     projection-version-changed for a cursor from before an upgrade that built the list anew: read \
                     again from the first page. 409 projection-version-removed when a newer node replaced the list \
                     that this one reads.",
                )
                .description(
                    "Live. GET /projections/cicada.flow-runs/changes says when to read again, and GET \
                     /changes?prefix=<run> for one run.",
                )
                .input::<Query<FlowRunsQuery>>()
                .response::<200, Json<FlowRunPage>>()
            }),
        )
        .api_route(
            "/flows/stats",
            get_with(stats, |op| {
                described(
                    op,
                    &[Scope::Read],
                    "getFlowStats",
                    "Counts of flow runs per flow and status, over every run that matches the filters. It reads each \
                     run it counts. 404 no-such-projection when the serving node does not keep the list.",
                )
                .input::<Query<FlowStatsQuery>>()
                .response::<200, Json<FlowStatsView>>()
            }),
        )
        .api_route(
            "/flows/types",
            get_with(types, |op| {
                described(
                    op,
                    &[Scope::Read, Scope::Worker],
                    "listFlowTypes",
                    "The registered types that are flows, each with the JSON Schema of its input: what a form to start \
                     a run needs.",
                )
                .response::<200, Json<FlowTypeListView>>()
            }),
        )
}

async fn list(State(system): State<ActorSystem>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let params = Params::of(req.uri())?;
        let mut query = filtered(&system, &params)?;
        if let Some(parent) = params.address("parent")? {
            query = query.parent(&parent);
        }
        let statuses: Vec<&str> = params.all("status").map(status).collect::<Result<_, _>>()?;
        if !statuses.is_empty() {
            query = query.filter_any("status", statuses);
        }
        query = paged(query, &params)?;
        let limit = params.limit()?;
        let only_stuck = params.flag("stuck")?.unwrap_or(false);
        let ended = Ended::new(params.instant("endedSince")?, params.instant("endedUntil")?, only_stuck)?;
        // The list has no order by end and does not know which runs are stuck, so these reads look through the ended or
        // the active runs, up to one full page of rows.
        let query = match (ended.is_set(), only_stuck) {
            (true, _) => query.filter("phase", "ended").limit(MAX_PAGE_SIZE),
            (_, true) => query.filter("phase", "active").limit(MAX_PAGE_SIZE),
            _ => query.limit(limit),
        };
        let page = query.page().await.map_err(failed)?;
        let mut turns = if only_stuck { next_turns(&system, page.items.iter()).await? } else { BTreeMap::new() };
        let matches = |item: &ProjectedRow<FlowRunRow>| match only_stuck {
            true => turns.get(&item.source).is_some_and(|turn| may_be_stuck(&item.row, turn)),
            false => ended.takes(item.row.ended_at),
        };
        let (mut chosen, mut next) = (Vec::new(), page.next.clone());
        for (at, item) in page.items.iter().enumerate().filter(|(_, item)| matches(item)) {
            chosen.push(item);
            if chosen.len() == limit {
                if at + 1 < page.items.len() {
                    next = Some(page.cursor_after(item));
                }
                break;
            }
        }
        if !only_stuck {
            turns = next_turns(&system, chosen.iter().copied()).await?;
        }
        let mut items = views(&system, &chosen, &turns).await?;
        if only_stuck {
            items.retain(|run| run.stuck.is_some());
        }
        Ok(json(StatusCode::OK, &FlowRunPage { items, next: next.map(|cursor| cursor.0), complete: page.complete }))
    })
    .await
}

async fn stats(State(system): State<ActorSystem>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let query = filtered(&system, &Params::of(req.uri())?)?;
        let counts = query.count_by(&["type", "status"]).await.map_err(failed)?;
        let mut total = FlowStatusCounts::default();
        let mut types: BTreeMap<String, FlowStatusCounts> = BTreeMap::new();
        for group in counts.groups {
            // Every row has both.
            let (Some(flow), Some(status)) = (group.values.get("type"), group.values.get("status")) else { continue };
            let Some(status) = FlowRunStatus::from_name(status) else { continue };
            total.add(status, group.count);
            types.entry(flow.clone()).or_default().add(status, group.count);
        }
        let types = types.into_iter().map(|(flow_type, counts)| FlowTypeStatsView { flow_type, counts }).collect();
        Ok(json(StatusCode::OK, &FlowStatsView { total, types, complete: counts.complete }))
    })
    .await
}

async fn types(State(system): State<ActorSystem>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let types = system.types().await?;
        let flows = types.iter().map(|registered| &*registered.contract).filter(|contract| is_flow(contract));
        let items = flows.map(|flow| FlowTypeView {
            flow_type: flow.type_name().to_string(),
            input: property_schema(flow.state_schema(), "input").unwrap_or(Value::Bool(true)),
        });
        Ok(json(StatusCode::OK, &FlowTypeListView { items: items.collect() }))
    })
    .await
}

/// A read of the list with the filters that the runs and their counts share.
fn filtered(system: &ActorSystem, params: &Params) -> Result<RowsQuery<FlowRuns>, ApiError> {
    listed(system, params, LIST, ("startedSince", "startedUntil"))
}

fn status(raw: &str) -> Result<&'static str, ApiProblem> {
    let known = FlowRunStatus::from_name(raw);
    known.map(FlowRunStatus::name).ok_or_else(|| {
        let names = FlowRunStatus::ALL.map(FlowRunStatus::name).join(", ");
        ApiProblem::bad_request(format!("status must be one of {names}: '{raw}'"))
    })
}

pub(super) fn failed(error: RowsError) -> ApiError {
    rows_failed(FlowRuns::NAME, error)
}

/// The next turn of each run of `rows`, by what its row says of it.
pub(super) async fn next_turns(
    system: &ActorSystem,
    rows: impl Iterator<Item = &ProjectedRow<FlowRunRow>>,
) -> Result<BTreeMap<ActorAddress, NextTurn>, ApiError> {
    let asked: Vec<_> =
        rows.map(|item| standing(&item.row).ask(&item.source, item.row.status == FlowRunStatus::Cancelling)).collect();
    Ok(system.next_turns(&asked).await?)
}

fn standing(row: &FlowRunRow) -> Standing {
    match row {
        _ if row.status.is_ended() => Standing::Ended,
        _ if row.armed.is_some() => Standing::Armed,
        _ if row.waiting.is_some() => Standing::Waits,
        _ => Standing::New,
    }
}

/// Whether the run of `row` may be stuck: only its state and its mailbox of one moment tell.
pub(super) fn may_be_stuck(row: &FlowRunRow, turn: &NextTurn) -> bool {
    standing(row).may_be_stuck(turn)
}

/// The runs of `rows` with what `turns` says of them. Those that may be stuck are read once more, all in one call, as a
/// row can be a moment behind its run: only the state and the mailbox of one moment tell.
async fn views(
    system: &ActorSystem,
    rows: &[&ProjectedRow<FlowRunRow>],
    turns: &BTreeMap<ActorAddress, NextTurn>,
) -> Result<Vec<FlowRunView>, ApiError> {
    let doubtful =
        |item: &&&ProjectedRow<FlowRunRow>| turns.get(&item.source).is_some_and(|turn| may_be_stuck(&item.row, turn));
    let doubtful: Vec<_> = rows.iter().filter(doubtful).map(|item| item.source.clone()).collect();
    let mut read = HashMap::new();
    if !doubtful.is_empty() {
        for run in system.get_actors(&doubtful).await? {
            // One that is no flow run's state has no row.
            if let Ok(state) = state(&run) {
                read.insert(run.address, (run.version, state));
            }
        }
    }
    let asked: Vec<_> = read.iter().map(|(run, (_, state))| look::ask(run, state)).collect();
    let again = if asked.is_empty() { BTreeMap::new() } else { system.next_turns(&asked).await? };
    let view = |item: &&ProjectedRow<FlowRunRow>| {
        let mut view = view(item);
        match (read.get(&item.source), again.get(&item.source)) {
            (Some((version, state)), Some(turn)) => {
                look::describe(&mut view, turn, state.tries);
                view.stuck = look::stuck(state, *version, turn);
            }
            _ => {
                if let Some(turn) = turns.get(&item.source) {
                    look::describe(&mut view, turn, item.row.tries);
                }
            }
        }
        view
    };
    Ok(rows.iter().map(view).collect())
}

/// A row as the wire has a run; the output is in the run alone.
fn view(item: &ProjectedRow<FlowRunRow>) -> FlowRunView {
    let row = item.row.clone();
    let mut view = FlowRunView::new(item.source.clone(), row.status, row.started_at);
    view.failure = row.failure;
    view.waiting = row.waiting;
    view.ended_at = row.ended_at;
    view.retries = row.retries;
    view.not_retryable = row.not_retryable;
    view.labels = row.labels;
    view.parent = row.parent;
    view
}
