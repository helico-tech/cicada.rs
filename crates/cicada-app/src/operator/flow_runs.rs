//! The commands of flow runs (ADR 0122), on the flow routes of the server: `run`, `get run`, `get runs`, `signal run`,
//! `cancel run` and `retry run`. A table gives a line as each step is done; JSON and YAML give one object at the end.

use std::io::Write;
use std::time::{Duration, Instant};

use anyhow::{Context as _, bail};
use cicada::ActorAddress;
use cicada::api::flows::{FlowRunStatus, FlowRunView};
use cicada::api::problem_types;
use cicada::time::format_instant;
use cicada_client::{ActorClient, ClientError, ClientResult, FlowRunsQuery};
use serde_json::{Value, json};

use super::{POLL, done, found, say};
use crate::cli::{Page, RunWait};
use crate::output::{Format, ListedRun, one, structured};

/// The longest wait of one request, well below the timeout of a request; a longer `--wait` asks again.
const WAIT_SLICE: Duration = Duration::from_secs(20);

/// `run`.
pub(super) async fn start(
    client: &ActorClient,
    run: &ActorAddress,
    input: Value,
    RunWait { wait }: RunWait,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let started = explained(client, run, client.start_run(run, input).await).await?;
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

/// `get run`.
pub(super) async fn get(
    client: &ActorClient,
    run: &ActorAddress,
    RunWait { wait }: RunWait,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let Some(wait) = wait else {
        let view = explained(client, run, client.get_run(run).await).await?;
        return one(out, format, &found(view, || format!("run {run}"))?);
    };
    let view = ended(client, run, wait, 0).await?;
    print_end(&view, &json!(view), wait, 0, format, out)
}

/// `get runs`: the runs that `query` finds, up to the limit of `page`, or all. A page can be short while there is a
/// next one, so it reads on until it has enough. A list that is not complete adds a line on standard error; a `409` on
/// a later page fails, as the pages before were of another version.
pub(super) async fn list(client: &ActorClient, query: FlowRunsQuery, page: Page) -> anyhow::Result<Vec<ListedRun>> {
    let mut runs = Vec::new();
    let mut warned = false;
    let mut query = query.limit(page.limit);
    loop {
        let next = match client.list_runs(&query).await {
            Ok(next) => next,
            Err(e) => match e.problem().map(|p| (p.status, p.problem_type.as_str())) {
                Some((_, problem_types::PROJECTION_VERSION_CHANGED)) => {
                    bail!("the list of flow runs changed versions while it was read; run the command again")
                }
                Some((404, kind)) if kind != problem_types::NO_SUCH_PROJECTION => {
                    return Err(anyhow::Error::from(e).context(NO_LIST));
                }
                _ => return Err(e.into()),
            },
        };
        if !next.complete && !warned {
            eprintln!("the list of flow runs is still being built: runs may be missing");
            warned = true;
        }
        runs.extend(next.items.into_iter().map(ListedRun));
        match next.next {
            Some(cursor) if page.all => query = query.after(cursor),
            Some(cursor) if runs.len() < page.limit => query = query.after(cursor).limit(page.limit - runs.len()),
            _ => return Ok(runs),
        }
    }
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
        bail!("timed out after {wait}: run {run} is still {}{waits}", view.status.name());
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
/// token may still read the run, and only what it may not do is refused. The check for web pages (ADR 0112) refuses the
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
        }
        _ => false,
    }
}
