//! The list of flow runs over HTTP (ADR 0128): the pages and the counts of the projection [`FlowRuns`], and the types
//! that are flows.

use std::collections::BTreeMap;

use aide::axum::ApiRouter;
use aide::axum::routing::get_with;
use axum::Json;
use axum::extract::{Query, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use cicada::TypeName;
use cicada::api::flows::{
    FlowRunPage, FlowRunStatus, FlowRunView, FlowStatsView, FlowStatusCounts, FlowTypeListView, FlowTypeStatsView,
    FlowTypeView,
};
use cicada::api::problem_types;
use cicada::projection::{ProjectedRow, Projection, RowsError, RowsQuery};
use cicada::runtime::ActorSystem;
use cicada::schema::property_schema;
use cicada::time::Timestamp;
use cicada_axum::support::{self, ApiError, ApiProblem, Params, described, json, rows_failed, run};
use cicada_axum::{MAX_PAGE_SIZE, Scope};
use schemars::JsonSchema;
use serde_json::Value;

use super::is_flow;
use crate::flow_runs::{FlowRunRow, FlowRuns};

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
        if params.get("order").is_none() || params.descending()? {
            query = query.descending();
        }
        if let Some(cursor) = params.cursor() {
            query = query.after(cursor);
        }
        let limit = params.limit()?;
        let ended_since = params.instant("endedSince")?;
        // The list has no order by end, so the read looks through the ended runs, up to one full page of rows.
        let query = match ended_since {
            Some(_) => query.filter("phase", "ended").limit(MAX_PAGE_SIZE),
            None => query.limit(limit),
        };
        let page = query.page().await.map_err(failed)?;
        let matches = |row: &FlowRunRow| ended_since.is_none_or(|since| row.ended_at.is_some_and(|at| at >= since));
        let (mut items, mut next) = (Vec::new(), page.next.clone());
        for (at, item) in page.items.iter().enumerate().filter(|(_, item)| matches(&item.row)) {
            items.push(view(item));
            if items.len() == limit {
                if at + 1 < page.items.len() {
                    next = Some(page.cursor_after(item));
                }
                break;
            }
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
    if system.projection(FlowRuns::NAME).is_none() {
        let why = format!(
            "This node keeps no list of flow runs: its host declares the projection {} with \
             `.project(cicada_actors::FlowRuns)`",
            FlowRuns::NAME
        );
        let missing = problem_types::NO_SUCH_PROJECTION;
        return Err(ApiProblem::new(StatusCode::NOT_FOUND, missing, "No such projection", why).into());
    }
    let (filter, _) = params.actor_filter()?;
    let mut types: Vec<&str> = params.all("type").collect();
    for name in &types {
        TypeName::parse(name).map_err(|e| ApiProblem::bad_request(format!("type: {e}")))?;
    }
    // A prefix of one type reads the runs of that type alone, which the store finds by its index.
    if types.is_empty()
        && let Some((name, _)) = filter.prefix.split_once('/')
        && TypeName::parse(name).is_ok()
    {
        types.push(name);
    }
    // No other version: the older rows have no phase, and a page would mix two forms.
    let mut query = system.rows::<FlowRuns>().version(FlowRuns::VERSION);
    if !types.is_empty() {
        query = query.filter_any("type", types);
    }
    for (name, value) in &filter.labels {
        query = query.label(name, value);
    }
    let started = |name| params.instant(name).map(|at| at.map(|at| at.timestamp_millis()));
    let (since, until) = (started("startedSince")?.unwrap_or(i64::MIN), started("startedUntil")?.unwrap_or(i64::MAX));
    Ok(query.prefix(filter.prefix).ord(since..until))
}

fn status(raw: &str) -> Result<&'static str, ApiProblem> {
    let known = FlowRunStatus::from_name(raw);
    known.map(FlowRunStatus::name).ok_or_else(|| {
        let names = FlowRunStatus::ALL.map(FlowRunStatus::name).join(", ");
        ApiProblem::bad_request(format!("status must be one of {names}: '{raw}'"))
    })
}

fn failed(error: RowsError) -> ApiError {
    rows_failed(FlowRuns::NAME, error)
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
