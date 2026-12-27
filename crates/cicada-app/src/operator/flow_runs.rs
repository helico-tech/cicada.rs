//! The commands of flow runs (ADR 0122), on the flow routes of the server: `run`, `get run`, `get runs`, `signal run`,
//! `cancel run`, `cancel runs`, `retry run` and `retry runs`. A table gives a line as each step is done; JSON and YAML
//! give one object at the end.

use std::io::Write;
use std::time::{Duration, Instant};

use anyhow::{Context as _, bail};
use chrono::Utc;
use cicada::ActorAddress;
use cicada::api::flows::{
    BulkCancelFlowRunsRequest, BulkFlowRunsResponse, BulkRetryFlowRunsRequest, FlowRunInclude, FlowRunStatus,
    FlowRunStuckReason, FlowRunView, StartFlowRunRequest,
};
use cicada::api::problem_types;
use cicada::time::format_instant;
use cicada_client::{ActorClient, ClientError, ClientResult, FlowRunsQuery};
use serde_json::{Value, json};

use super::{POLL, bulk_text, done, found, kept_list, say, warn_incomplete};
use crate::cli::{CancelRuns, Cli, Page, RetryRuns, RunWait};
use crate::output::{Format, ListedRun, age, list as table, one, structured};

/// The longest wait of one request, well below the timeout of a request; a longer `--wait` asks again.
const WAIT_SLICE: Duration = Duration::from_secs(20);

/// `run`.
pub(super) async fn start(
    client: &ActorClient,
    run: &ActorAddress,
    request: &StartFlowRunRequest,
    RunWait { wait }: RunWait,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let started = explained(client, run, client.start_run_with(run, request).await).await?;
    let text = match started.created {
        true => format!("run {run} started"),
        false => format!("run {run} exists; its first input stays, this one is not used"),
    };
    let created = started.created;
    let Some(wait) = wait else { return done(out, format, &text, json!(started)) };
    if is_lines(format) {
        say(out, &text)?;
    }
    let view = ended(client, run, wait, 0).await.with_context(|| {
        let what = if created { "is started" } else { "exists" };
        format!("run {run} {what}, but its end could not be read")
    })?;
    let mut result = json!(view);
    result["created"] = json!(created);
    print_end(&view, &result, wait, 0, format, out)
}

/// `get run`. With `--wait` it is about the end, so it reads no steps.
pub(super) async fn get(
    client: &ActorClient,
    run: &ActorAddress,
    RunWait { wait }: RunWait,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let Some(wait) = wait else {
        let view = explained(client, run, client.get_run_with(run, &[FlowRunInclude::Steps]).await).await?;
        let view = found(view, || format!("run {run}"))?;
        one(out, format, &view)?;
        if is_lines(format) {
            if let Some(why) = why_it_waits(&view) {
                writeln!(out)?;
                why.iter().try_for_each(|line| say(out, line))?;
            }
            if let Some(steps) = view.steps.as_ref().filter(|steps| !steps.is_empty()) {
                writeln!(out)?;
                table(out, format, steps)?;
            }
        }
        return Ok(());
    };
    let view = ended(client, run, wait, 0).await?;
    print_end(&view, &json!(view), wait, 0, format, out)
}

/// What keeps `view` from going on, in lines: it is stuck, its mailbox is paused, or the step it is at fails. None for
/// a run that goes on or has ended.
fn why_it_waits(view: &FlowRunView) -> Option<Vec<String>> {
    let now = Utc::now();
    if let Some(stuck) = &view.stuck {
        let since = stuck.since.map(|at| format!(" for {}", age(at, now))).unwrap_or_default();
        let what = match stuck.reason {
            FlowRunStuckReason::Failed => "its last turn failed",
            FlowRunStuckReason::Cancelled => "its next turn was cancelled",
            FlowRunStuckReason::Purged => "its next turn was purged from its mailbox",
            FlowRunStuckReason::Unknown => "the message of its next turn is gone",
            FlowRunStuckReason::NotStarted => "its start ended before its first turn",
            _ => stuck.reason.name(),
        };
        let error = stuck.error.as_ref().map(|error| format!(": {error}")).unwrap_or_default();
        return Some(vec![format!("stuck{since}: {what}{error}"), "`retry run` moves it on".to_owned()]);
    }
    if view.paused {
        return Some(vec![format!("paused: it does nothing until `resume {}`", view.run)]);
    }
    (view.failures > 0).then(|| {
        let times = if view.failures == 1 { "once".to_owned() } else { format!("{} times", view.failures) };
        let error = view.last_error.as_ref().map(|error| format!(": {error}")).unwrap_or_default();
        vec![format!("the step it is at failed {times} and is tried again{error}")]
    })
}

/// `get runs`: the runs that `query` finds, up to the limit of `page`, or all.
pub(super) async fn list(client: &ActorClient, query: FlowRunsQuery, page: Page) -> anyhow::Result<Vec<ListedRun>> {
    let query = &query;
    let runs = kept_list("flow runs", NO_LIST, page, |cursor, limit| async move {
        let next = client.list_runs(&cursor.into_iter().fold(query.clone().limit(limit), FlowRunsQuery::after)).await?;
        Ok((next.items, next.next, next.complete))
    });
    Ok(runs.await?.into_iter().map(ListedRun).collect())
}

/// What to do about a server without the route of the list.
const NO_LIST: &str = "the server has no list of flow runs; its app adds it with \
                       `App::routes(cicada::actors::flow_routes)` and `App::project(cicada::actors::FlowRuns)`, from \
                       0.42.0 on";

/// `signal run`.
pub(super) async fn signal(
    client: &ActorClient,
    run: &ActorAddress,
    name: &str,
    value: Value,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let sent = explained(client, run, client.signal_run(run, name, value, None).await).await?;
    let due = sent.deliver_at.map(format_instant);
    done(out, format, &format!("signal {name} sent to run {run}"), json!({"id": sent.id, "deliverAt": due}))
}

/// `cancel run`.
pub(super) async fn cancel(
    client: &ActorClient,
    run: &ActorAddress,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let sent = explained(client, run, client.cancel_run(run).await).await?;
    let due = sent.deliver_at.map(format_instant);
    done(out, format, &format!("run {run} asked to cancel"), json!({"id": sent.id, "deliverAt": due}))
}

/// `retry run`.
pub(super) async fn retry(
    client: &ActorClient,
    run: &ActorAddress,
    RunWait { wait }: RunWait,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let sent = explained(client, run, client.retry_run(run).await).await?;
    let text = format!("run {run} retried");
    let Some(wait) = wait else { return done(out, format, &text, json!(sent)) };
    if is_lines(format) {
        say(out, &text)?;
    }
    let view = ended(client, run, wait, sent.retries).await;
    let view = view.with_context(|| format!("run {run} is retried, but its end could not be read"))?;
    print_end(&view, &json!(view), wait, sent.retries, format, out)
}

/// `cancel runs`.
pub(super) async fn cancel_many(
    client: &ActorClient,
    CancelRuns { runs, prefix, labels, stuck }: CancelRuns,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let runs = (!runs.is_empty()).then_some(runs);
    let request = BulkCancelFlowRunsRequest { runs, prefix, labels: Cli::labels(labels), stuck: stuck.then_some(true) };
    many_done(client.bulk_cancel_runs(&request).await, "runs asked to cancel", format, out)
}

/// `retry runs`.
pub(super) async fn retry_many(
    client: &ActorClient,
    RetryRuns { runs, prefix, labels, ended_since, ended_until, stuck }: RetryRuns,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let runs = (!runs.is_empty()).then_some(runs);
    let labels = Cli::labels(labels);
    let stuck = stuck.then_some(true);
    let request = BulkRetryFlowRunsRequest { runs, prefix, labels, ended_since, ended_until, stuck };
    many_done(client.bulk_retry_runs(&request).await, "runs retried", format, out)
}

/// Prints the `answer` about many runs, to which `what` was done. Its error says what to do about a server without the
/// routes. One that only keeps no list says so itself.
fn many_done(
    answer: ClientResult<BulkFlowRunsResponse>,
    what: &str,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let missing = |e: &ClientError| {
        e.problem().is_some_and(|p| p.status == 404 && p.problem_type != problem_types::NO_SUCH_PROJECTION)
    };
    let did = match answer {
        Err(error) if missing(&error) => {
            return Err(anyhow::Error::from(error).context(
                "the server cannot act on many runs in one call; its app adds that with \
                 `App::routes(cicada::actors::flow_routes)`, from 0.42.0 on",
            ));
        }
        answer => answer?,
    };
    if !did.complete {
        warn_incomplete("flow runs");
    }
    done(out, format, &bulk_text(what, did.affected, did.more), json!(did))
}

/// The run once it has ended after at least `retries` retries, or as it is when `wait` is over.
async fn ended(client: &ActorClient, run: &ActorAddress, wait: Duration, retries: u32) -> anyhow::Result<FlowRunView> {
    let begun = Instant::now();
    loop {
        let left = wait.saturating_sub(begun.elapsed());
        // In whole milliseconds, for a text that every reader of a duration takes.
        let slice = Duration::from_millis(left.min(WAIT_SLICE).as_millis() as u64);
        let view = explained(client, run, client.wait_run(run, slice, retries).await).await?;
        let view = found(view, || format!("run {run}"))?;
        let over = has_ended(&view, retries) || begun.elapsed() + Duration::from_millis(1) >= wait;
        if over {
            return Ok(view);
        }
        // A node that stops answers at once.
        tokio::time::sleep(POLL).await;
    }
}

fn has_ended(view: &FlowRunView, retries: u32) -> bool {
    view.status.is_ended() && view.retries >= retries
}

/// What `--wait` prints of the run it read last: the output of a done one, or `result` for JSON and YAML. Any other
/// end, and none in time, is an error, after the JSON or YAML.
fn print_end(
    view: &FlowRunView,
    result: &Value,
    wait: Duration,
    retries: u32,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    if !is_lines(format) {
        structured(out, format, result)?;
    }
    let run = &view.run;
    if !has_ended(view, retries) {
        let waits = view.waiting.as_ref().map(|id| format!(", waiting for {id}")).unwrap_or_default();
        // The `Debug` of no time at all is `0ns`.
        let wait = if wait.is_zero() { "0s".to_owned() } else { format!("{wait:?}") };
        let stuck = view.stuck.as_ref().map(|_| format!(", stuck; see `get run {run}`")).unwrap_or_default();
        bail!("timed out after {wait}: run {run} is still {}{waits}{stuck}", view.status.name());
    }
    match view.status {
        FlowRunStatus::Done if is_lines(format) => {
            structured(out, Format::Json, view.output.as_ref().unwrap_or(&Value::Null))
        }
        FlowRunStatus::Done => Ok(()),
        FlowRunStatus::Failed => {
            bail!("run {run} failed: {}", view.failure.as_deref().unwrap_or("no reason is stored"))
        }
        other => bail!("run {run} was {}", other.name()),
    }
}

fn is_lines(format: Format) -> bool {
    matches!(format, Format::Table | Format::Wide)
}

/// The `answer` about `run`, whose error says that the run was not found, or what to do about a server without the flow
/// routes.
async fn explained<T>(client: &ActorClient, run: &ActorAddress, answer: ClientResult<T>) -> anyhow::Result<T> {
    let error = match answer {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    if error.problem().is_some_and(|p| p.problem_type == problem_types::NO_SUCH_INSTANCE) {
        bail!("run {run} not found");
    }
    let missing = routes_missing(client, run, &error).await;
    let error = anyhow::Error::from(error);
    if missing {
        Err(error.context(
            "the server has no flow routes; its app adds them with `App::routes(cicada::actors::flow_routes)`",
        ))
    } else {
        Err(error)
    }
}

/// Whether `error` comes from a server without the flow routes: the path is not there, or the token check refuses it,
/// as a path that is not there needs an `operator` token. A `403` can have another cause. With the routes a `read`
/// token may still read the run, and only what it may not do is refused; a `worker` token that is limited to types may
/// do neither (ADR 0146), but it may ask for the types of flows. The check for web pages (ADR 0112) refuses the
/// whole server, also `GET /health`, which no token check covers.
async fn routes_missing(client: &ActorClient, run: &ActorAddress, error: &ClientError) -> bool {
    let Some(problem) = error.problem() else { return false };
    match problem.status {
        404 => problem.problem_type != problem_types::NO_SUCH_TYPE,
        403 => {
            let refused = |error: ClientError| error.problem().is_some_and(|p| p.status == 403);
            problem.problem_type == problem_types::FORBIDDEN
                && client.health().await.is_ok()
                && client.get_run(run).await.is_err_and(refused)
                && !client.flow_routes_refuse().await
        }
        _ => false,
    }
}
