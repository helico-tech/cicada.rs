//! The operator commands: one parsed [`Cli`] run against a node over HTTP, through [`ActorClient`].

use std::collections::BTreeSet;
use std::io::{BufRead, IsTerminal as _, Write};
use std::time::Duration;

use anyhow::{Context as _, anyhow, bail};
use cicada::api::flows::StartFlowRunRequest;
use cicada::api::{
    BulkActorsRequest, BulkFailuresRequest, BulkRequest, BulkResponse, MessageState, MessageStatusView, PageView,
    ProjectedRowView, problem_types,
};
use cicada::projection::RemoveProjectionResult;
use cicada::runtime::BULK_LIMIT;
use cicada::store::{MessageId, RemoveTypeResult};
use cicada::time::format_instant;
use cicada::{ActorFilter, CreateOptions, MessageFilter, OutcomesQuery, SendOptions};
use cicada_client::{ActorClient, CancelOutcome, ClientError, ClientResult, ContainersQuery, FlowRunsQuery, RowsQuery};
use serde_json::json;

mod containers;
mod flow_runs;

use containers::LogPrinter;

use crate::Env;
use crate::cli::{
    Actors, Cancel, Cli, Command, ConfigCommand, Create, Delete, Describe, Dismiss, Failures, Get, Page, PauseTarget,
    Replace, Retry, Selection, SendArgs, Signal, WatchArgs,
};
use crate::config::{self, Config, Overrides, Target};
use crate::output::{self, Format, list, one, settings_table, structured};

/// `error` and its causes, each cause only when the text so far does not already hold it (a `ClientError` repeats
/// its source in its own message).
pub(crate) fn error_text(error: &anyhow::Error) -> String {
    let mut text = error.to_string();
    for cause in error.chain().skip(1).map(ToString::to_string) {
        if !text.contains(&cause) {
            text = format!("{text}: {cause}");
        }
    }
    text
}

/// How long a CLI request may take.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The pause between two reads of `send --wait`.
const POLL: Duration = Duration::from_millis(100);

/// Runs `cli` with the environment `env`, writing results to `out`; `name` is the binary as it was called, for the
/// hints, `node` whether it hosts types and so has `dev`, and `terminal` whether `out` is a terminal. Any error means
/// exit code 1.
pub(crate) async fn run(
    cli: Cli,
    name: &str,
    node: bool,
    env: &Env,
    out: &mut (dyn Write + Send),
    terminal: bool,
) -> anyhow::Result<()> {
    run_or_at(cli, name, node, env, out, terminal, config::LOCAL_NODE).await
}

/// [`run`], with `local` as the server when no flag, variable or context gives one.
async fn run_or_at(
    cli: Cli,
    name: &str,
    node: bool,
    env: &Env,
    out: &mut (dyn Write + Send),
    terminal: bool,
    local: &str,
) -> anyhow::Result<()> {
    if let Command::Config(command) = cli.command {
        return config_command(command, cli.server, cli.token, name, env, out);
    }
    let flags = Overrides { context: cli.context, server: cli.server, token: cli.token };
    let file = Config::load(&config::path(env)?)?;
    let mut target = config::resolve_or(&flags, env, &file, name, Some(local))?;
    if config::resolve(&flags, env, &file, name).is_ok() {
        return run_on(target, cli.command, cli.output, name, out, terminal).await;
    }
    // Nobody named the local node, and any program can listen there: it gets only a token given for this command.
    target.token = config::trimmed(flags.token.as_deref());
    let with_token = target.token.is_some();
    // Asked first, as the terminal UI shows its errors on its own screen.
    match target.client(TIMEOUT)?.health().await {
        Ok(_) => {}
        Err(ClientError::Http(_)) => {
            let start = if node { format!("`{name} dev`") } else { "your app's `dev`".to_owned() };
            bail!("no server is named and {local} does not answer: start a node with {start}, or pass --server")
        }
        Err(e) => return Err(unnamed(e.into(), local, with_token)),
    }
    run_on(target, cli.command, cli.output, name, out, terminal).await.map_err(|e| unnamed(e, local, with_token))
}

/// `error` of a command that went to `local` because nothing named a server. An answer that is not one of Cicada's own
/// problems may come from another program on that port, so the error says where it came from; a `401` without a token
/// also says how to give one. Any other error stays as it is.
fn unnamed(error: anyhow::Error, local: &str, with_token: bool) -> anyhow::Error {
    let foreign = match error.chain().find_map(|cause| cause.downcast_ref::<ClientError>()) {
        Some(ClientError::Api(p)) if p.status == 401 && !with_token => {
            return anyhow!(
                "no server is named and {local} wants a token: name the server with --server or CICADA_SERVER to send it \
                 CICADA_TOKEN, or pass --token"
            );
        }
        Some(ClientError::Api(p)) => !p.problem_type.starts_with("urn:cicada:problem:"),
        Some(ClientError::Body(_)) => true,
        _ => false,
    };
    if foreign { error.context(format!("no server is named, so the command went to {local}")) } else { error }
}

/// Runs `command`, any but `config`, against `target`.
async fn run_on(
    target: Target,
    command: Command,
    output: Option<Format>,
    name: &str,
    out: &mut (dyn Write + Send),
    terminal: bool,
) -> anyhow::Result<()> {
    #[cfg(feature = "tui")]
    if let Command::Tui = command {
        return crate::tui::run(target).await;
    }
    let client = target.client(TIMEOUT)?;
    let format = output.unwrap_or(Format::Table);
    match command {
        Command::Get(get) => get_command(&client, get, format, out).await,
        Command::Describe(describe) => describe_command(&client, describe, output.unwrap_or(Format::Yaml), out).await,
        Command::Create(Create::Actor { actor, state, pinned_to, labels }) => {
            let mut options = CreateOptions::new();
            options.pinned_to = pinned_to;
            options.labels = Cli::labels(labels);
            let created = client.create_actor_with(&actor, state, options).await?;
            let verb = if created.created { "created" } else { "exists, left untouched" };
            done(out, format, &format!("actor {} {verb}", created.address), json!(created))
        }
        Command::Create(Create::Watch(WatchArgs { target, watcher })) => {
            let created = client.watch(&target, &watcher).await?;
            let verb = if created { "set" } else { "exists, left untouched" };
            let text = format!("watch of {watcher} on {target} {verb}");
            done(out, format, &text, json!({"target": target, "watcher": watcher, "created": created}))
        }
        Command::Delete(Delete::Actor { actor }) => {
            found(client.delete_actor(&actor).await?.then_some(()), || format!("actor {actor}"))?;
            say(out, &format!("actor {actor} deleted"))
        }
        Command::Delete(Delete::Actors { which, yes }) => {
            let request = actors(which);
            let deleted = if yes {
                client.bulk_delete_actors(&request).await?
            } else if std::io::stdin().is_terminal() {
                let answer =
                    async |question: &str| confirmed(question, &mut std::io::stdin().lock(), &mut std::io::stderr());
                delete_asked(&client, request, &target.server, answer).await?
            } else {
                bail!("nothing was deleted: there is no terminal to ask on; --yes deletes without a question");
            };
            bulk_done(out, format, "actors deleted", deleted)
        }
        Command::Delete(Delete::Watch(WatchArgs { target, watcher })) => {
            found(client.unwatch(&target, &watcher).await?.then_some(()), || {
                format!("watch of {watcher} on {target}")
            })?;
            say(out, &format!("watch of {watcher} on {target} removed"))
        }
        Command::Delete(Delete::Type { name }) => match client.remove_type(&name).await? {
            RemoveTypeResult::Removed => say(out, &format!("type {name} removed")),
            RemoveTypeResult::Absent => bail!("type {name} not found"),
            RemoveTypeResult::InUse => bail!("type {name} is in use: actors of it exist"),
        },
        Command::Delete(Delete::Projection { name }) => match client.remove_projection(&name).await? {
            RemoveProjectionResult::Removed { versions } => {
                let noun = if versions == 1 { "version" } else { "versions" };
                let text = format!("projection {name} removed: {versions} {noun}");
                done(out, format, &text, json!({"name": name, "versions": versions}))
            }
            RemoveProjectionResult::Absent => bail!("projection {name} not found"),
            RemoveProjectionResult::Declared => {
                bail!("projection {name} is declared by the server; remove it from the app on every node first")
            }
        },
        Command::Send(args) => send_command(&client, args, format, out).await,
        Command::Run { run, input, labels, wait } => {
            let request = StartFlowRunRequest { input, labels: Cli::labels(labels) };
            flow_runs::start(&client, &run, &request, wait, format, out).await
        }
        Command::Signal(Signal::Run { run, name, value }) => {
            flow_runs::signal(&client, &run, &name, value, format, out).await
        }
        Command::Logs { job, follow, tail } => {
            containers::logs(&client, &job, follow, tail, LogPrinter { format, terminal, out }).await
        }
        Command::Download { job, path, to, force } => {
            containers::download(&client, &job, &path, to.as_deref(), force, format, out).await
        }
        Command::Cancel(Cancel::Run { run }) => flow_runs::cancel(&client, &run, format, out).await,
        Command::Retry(Retry::Run { run, wait }) => flow_runs::retry(&client, &run, wait, format, out).await,
        Command::Cancel(Cancel::Runs(runs)) => flow_runs::cancel_many(&client, runs, format, out).await,
        Command::Retry(Retry::Runs(runs)) => flow_runs::retry_many(&client, runs, format, out).await,
        Command::Cancel(Cancel::Message { id }) => match client.cancel(&id).await? {
            CancelOutcome::Cancelled => say(out, &format!("message {id} cancelled")),
            CancelOutcome::Running => bail!("message {id} is running; stop its turn with `{name} cancel turn`"),
            CancelOutcome::AlreadyFinished => bail!("message {id} has already finished"),
            CancelOutcome::NotFound => bail!("message {id} not found"),
        },
        Command::Cancel(Cancel::Messages(selection)) => {
            bulk_done(out, format, "messages cancelled", client.bulk_cancel(&bulk(selection)).await?)
        }
        Command::Cancel(Cancel::Turn { actor }) => {
            if !client.cancel_turn(&actor).await? {
                bail!("no turn is running on actor {actor}");
            }
            say(out, &format!("turn on actor {actor} asked to cancel"))
        }
        Command::Retry(Retry::Message { id }) => {
            let receipt = found(client.retry(&id).await?, || format!("message {id}"))?;
            let due = receipt.deliver_at.map(format_instant);
            done(
                out,
                format,
                &format!("message {id} retried as {}", receipt.id),
                json!({"id": receipt.id, "deliverAt": due}),
            )
        }
        Command::Retry(Retry::Messages(selection)) => {
            bulk_done(out, format, "messages retried", client.bulk_retry(&failures(selection)).await?)
        }
        Command::Dismiss(Dismiss::Message { id }) => {
            if client.bulk_dismiss(&BulkFailuresRequest::ids(vec![id.clone()])).await?.affected == 0 {
                bail!("message {id} is not dismissed: it is unknown, did not fail, or was dismissed before");
            }
            say(out, &format!("message {id} dismissed"))
        }
        Command::Dismiss(Dismiss::Messages(selection)) => {
            bulk_done(out, format, "messages dismissed", client.bulk_dismiss(&failures(selection)).await?)
        }
        Command::DeliverNow { id } => {
            let message = found(client.deliver_now(&id).await?, || format!("message {id}"))?;
            done(out, format, &format!("message {id} due now"), json!(message))
        }
        Command::Pause(paused) => {
            let (done, what) = match paused.target() {
                PauseTarget::Actor(actor) => (client.pause_mailbox(&actor).await?, format!("actor {actor}")),
                PauseTarget::Actors(which) => {
                    let paused = client.bulk_pause_actors(&actors(which)).await?;
                    return bulk_done(out, format, "actors paused", paused);
                }
                PauseTarget::Type(name) => (client.pause_type(&name).await?, format!("type {name}")),
            };
            found(done.then_some(()), || what.clone())?;
            say(out, &format!("{what} paused"))
        }
        Command::Resume(paused) => {
            let (done, what) = match paused.target() {
                PauseTarget::Actor(actor) => (client.resume_mailbox(&actor).await?, format!("actor {actor}")),
                PauseTarget::Actors(which) => {
                    let resumed = client.bulk_resume_actors(&actors(which)).await?;
                    return bulk_done(out, format, "actors resumed", resumed);
                }
                PauseTarget::Type(name) => (client.resume_type(&name).await?, format!("type {name}")),
            };
            found(done.then_some(()), || what.clone())?;
            say(out, &format!("{what} resumed"))
        }
        Command::Replace(Replace::State { actor, file, expected_version }) => {
            let name = file.display();
            let text = std::fs::read_to_string(&file).with_context(|| format!("cannot read {name}"))?;
            let state = serde_json::from_str(&text).with_context(|| format!("{name} is not JSON"))?;
            let now = found(client.replace_state(&actor, state, expected_version).await?, || format!("actor {actor}"))?;
            done(out, format, &format!("state of actor {actor} replaced, now version {}", now.version), json!(now))
        }
        Command::Purge { actor } => {
            let purged = found(client.purge_mailbox(&actor).await?, || format!("actor {actor}"))?;
            done(out, format, &format!("{purged} messages of actor {actor} purged"), json!({"purged": purged}))
        }
        Command::Stats { prefix } => output::stats(out, format, &client.stats(&prefix).await?),
        Command::Health => {
            if !client.health().await? {
                bail!("{} is unhealthy: the node is stopping or its store does not answer", target.server);
            }
            say(out, &format!("{} is healthy", target.server))
        }
        Command::Config(_) => unreachable!("handled above"),
        #[cfg(feature = "tui")]
        Command::Tui => unreachable!("handled above"),
    }
}

/// `send`: creates the actor first when `--create` asks for it and it does not exist, and with `--wait` ends with the
/// outcome of the message. A table gives a line as each step is done; JSON and YAML give one object at the end.
async fn send_command(
    client: &ActorClient,
    args: SendArgs,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let SendArgs { actor, message_type, payload, .. } = args;
    let mut options = SendOptions::new();
    options.id = args.id;
    options.correlation_id = args.correlation_id;
    options.headers = args.headers.into_iter().collect();
    if let Some(delay) = args.delay {
        options = options.delay(delay);
    }
    if let Some(at) = args.at {
        options = options.at(at);
    }
    let lines = matches!(format, Format::Table | Format::Wide);
    let mut result = json!({});

    let send = || client.send_message(&actor, &message_type, payload.clone(), options.clone());
    let receipt = if let Some(state) = args.create {
        // The send comes before the create: it finds out whether the actor exists, and a message that the server
        // refuses creates nothing. But a message to a type with a first state would create the actor with that state
        // (ADR 0118), so there the create goes first, unless the type does not take the message.
        let ty = client.get_type(actor.type_name()).await?;
        let create_first = ty.is_some_and(|t| t.create_on_send.is_some() && t.messages.contains_key(&message_type));
        let absent = |e: &ClientError| e.problem().is_some_and(|p| p.problem_type == problem_types::NO_SUCH_INSTANCE);
        let mut sent = if create_first { None } else { Some(send().await) };
        let mut created = false;
        if sent.as_ref().is_none_or(|sent| sent.as_ref().is_err_and(absent)) {
            created = client.create_actor(&actor, state).await?.created;
            if created && lines {
                say(out, &format!("actor {actor} created"))?;
            }
            sent = None;
        }
        result["created"] = json!(created);
        match sent {
            Some(sent) => sent?,
            None => send().await?,
        }
    } else {
        send().await?
    };
    let id = receipt.id;
    let due = receipt.deliver_at.map(format_instant);
    if lines {
        let text = match (&due, receipt.duplicate) {
            (_, true) => format!("message {id} already accepted"),
            (Some(due), false) => format!("message {id} sent, due {due}"),
            (None, false) => format!("message {id} sent"),
        };
        say(out, &text)?;
    }
    result["id"] = json!(id);
    result["deliverAt"] = json!(due);
    result["duplicate"] = json!(receipt.duplicate);

    let mut ended = Ok(());
    if let Some(wait) = args.wait {
        let last = last_status(client, &id, wait).await?;
        result["status"] = json!(last.as_ref().map(|m| m.status));
        // Of a message that has not ended, the error of its last attempt.
        let error = |m: &MessageStatusView| if m.status.is_finished() { m.error.clone() } else { m.last_error.clone() };
        result["error"] = json!(last.as_ref().and_then(error));
        ended = outcome(&id, last.as_ref(), wait);
        if ended.is_ok() && lines {
            say(out, &format!("message {id} done"))?;
        }
    }
    if !lines {
        structured(out, format, &result)?;
    }
    ended
}

/// The status of message `id` once it is finished, or the last one read when `wait` is over; `None` when no read came
/// back in time.
async fn last_status(
    client: &ActorClient,
    id: &MessageId,
    wait: Duration,
) -> anyhow::Result<Option<MessageStatusView>> {
    let mut last = None;
    let reads = async {
        loop {
            let read = client.status(id).await;
            let read = read.with_context(|| format!("message {id} is sent, but its outcome could not be read"))?;
            let status = read.with_context(|| format!("message {id} is sent, but its record is gone"))?;
            let finished = status.status.is_finished();
            last = Some(status);
            if finished {
                return anyhow::Ok(());
            }
            tokio::time::sleep(POLL).await;
        }
    };
    if let Ok(read) = tokio::time::timeout(wait, reads).await {
        read?;
    }
    Ok(last)
}

/// What `send --wait` makes of the `last` status it read of message `id`: only a message that ended `done` is a success.
fn outcome(id: &MessageId, last: Option<&MessageStatusView>, wait: Duration) -> anyhow::Result<()> {
    let Some(last) = last else {
        bail!("timed out after {wait:?}: the server did not give the status of message {id}")
    };
    match last.status {
        MessageState::Done => Ok(()),
        MessageState::Failed => {
            bail!("message {id} failed: {}", last.error.as_deref().unwrap_or("no reason is stored"))
        }
        MessageState::Cancelled => bail!("message {id} was cancelled"),
        MessageState::Purged => bail!("message {id} was purged"),
        MessageState::Pending | MessageState::Running => {
            let state = if last.status == MessageState::Running { "running" } else { "pending" };
            let failure = last.last_error.as_ref().map(|e| format!("; its last attempt failed: {e}"));
            bail!("timed out after {wait:?}: message {id} is still {state}{}", failure.unwrap_or_default())
        }
    }
}

/// Says that the list of `what` misses some of them.
fn warn_incomplete(what: &str) {
    let items = what.rsplit(' ').next().unwrap_or(what);
    eprintln!("the list of {what} is still being built: {items} may be missing");
}

/// The items of the list of `what` that the server keeps as a projection, up to the limit of `page`, or all. `read`
/// gives the items after a cursor, at most a number of them, with the next cursor and whether the list is complete. A
/// page can be short while there is a next one, so it reads on until it has enough. A list that is not complete adds a
/// line on standard error; a `409` on a later page fails, as the pages before were of another version. A server without
/// the route fails with `no_list`, what to do about it.
async fn kept_list<T, F: Future<Output = ClientResult<(Vec<T>, Option<String>, bool)>>>(
    what: &str,
    no_list: &'static str,
    page: Page,
    read: impl Fn(Option<String>, usize) -> F,
) -> anyhow::Result<Vec<T>> {
    let (mut all, mut cursor, mut warned) = (Vec::new(), None, false);
    loop {
        let limit = if page.all { page.limit } else { page.limit - all.len() };
        let (items, next, complete) = match read(cursor, limit).await {
            Ok(next) => next,
            Err(e) => match e.problem().map(|p| (p.status, p.problem_type.as_str())) {
                Some((_, problem_types::PROJECTION_VERSION_CHANGED)) => {
                    bail!("the list of {what} changed versions while it was read; run the command again")
                }
                Some((404, kind)) if kind != problem_types::NO_SUCH_PROJECTION => {
                    return Err(anyhow::Error::from(e).context(no_list));
                }
                _ => return Err(e.into()),
            },
        };
        if !complete && !warned {
            warn_incomplete(what);
            warned = true;
        }
        all.extend(items);
        cursor = next;
        if cursor.is_none() || (!page.all && all.len() >= page.limit) {
            return Ok(all);
        }
    }
}

// The closures given to `pages` copy references into `async move` blocks: the future of a command must be `Send`, which
// the compiler cannot prove for an async closure that borrows.
async fn get_command(
    client: &ActorClient,
    get: Get,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    match get {
        Get::Actors { prefix, labels, paused, page } => {
            let filter = Cli::labels(labels).into_iter().fold(ActorFilter::prefix(prefix), |f, (n, v)| f.label(n, v));
            let filter = &paused.into_iter().fold(filter, ActorFilter::paused);
            let items = pages(page, |c| async move {
                Ok(client.list_actors(filter.clone(), c.as_deref(), Some(page.limit)).await?)
            });
            list(out, format, &items.await?)
        }
        Get::Actor { actor } => one(out, format, &found(client.get_actor(&actor).await?, || format!("actor {actor}"))?),
        Get::Run { run, wait } => flow_runs::get(client, &run, wait, format, out).await,
        Get::Runs {
            types,
            statuses,
            stuck,
            prefix,
            labels,
            parent,
            started_since,
            started_until,
            ended_since,
            ended_until,
            asc,
            page,
        } => {
            let mut query = types.iter().fold(FlowRunsQuery::new(), |q, name| q.flow_type(name.as_str()));
            query = statuses.into_iter().fold(query, FlowRunsQuery::status);
            query = labels.iter().fold(query, |q, (name, value)| q.label(name, value));
            query = parent.iter().fold(query, FlowRunsQuery::parent);
            query = started_since.into_iter().fold(query, FlowRunsQuery::started_since);
            query = started_until.into_iter().fold(query, FlowRunsQuery::started_until);
            query = ended_since.into_iter().fold(query, FlowRunsQuery::ended_since);
            query = ended_until.into_iter().fold(query, FlowRunsQuery::ended_until);
            if stuck {
                query = query.stuck();
            }
            if !prefix.is_empty() {
                query = query.prefix(prefix);
            }
            if asc {
                query = query.oldest_first();
            }
            list(out, format, &flow_runs::list(client, query, page).await?)
        }
        Get::Container { job } => containers::get(client, &job, format, out).await,
        Get::Files { job } => list(out, format, &containers::files(client, &job).await?),
        Get::Containers { types, statuses, prefix, labels, created_since, created_until, asc, page } => {
            let mut query = types.iter().fold(ContainersQuery::new(), |q, name| q.job_type(name.as_str()));
            query = statuses.into_iter().fold(query, ContainersQuery::status);
            query = labels.iter().fold(query, |q, (name, value)| q.label(name, value));
            query = created_since.into_iter().fold(query, ContainersQuery::created_since);
            query = created_until.into_iter().fold(query, ContainersQuery::created_until);
            if !prefix.is_empty() {
                query = query.prefix(prefix);
            }
            if asc {
                query = query.oldest_first();
            }
            list(out, format, &containers::list(client, query, page).await?)
        }
        Get::Children { actor, page } => {
            let actor = &actor;
            let items = pages(page, |c| async move {
                found(client.children(actor, c.as_deref(), Some(page.limit)).await?, || format!("actor {actor}"))
            });
            list(out, format, &items.await?)
        }
        Get::Tree { actor, max, root } => {
            let max = usize::try_from(max).unwrap_or(usize::MAX);
            crate::tree::Tree::read(client, &actor, max, root).await?.write(out, format)
        }
        Get::Mailbox { actor, page } => {
            let actor = &actor;
            let items = pages(page, |c| async move {
                found(client.mailbox(actor, c.as_deref(), Some(page.limit)).await?, || format!("actor {actor}"))
            });
            list(out, format, &items.await?)
        }
        Get::Messages { prefix, message_type, correlation_id, overdue, page } => {
            let mut filter = MessageFilter::prefix(prefix);
            (filter.message_type, filter.correlation_id, filter.overdue) = (message_type, correlation_id, overdue);
            let filter = &filter;
            let items = pages(page, |c| async move {
                Ok(client.list_pending(filter.clone(), c.as_deref(), Some(page.limit)).await?)
            });
            list(out, format, &items.await?)
        }
        Get::Message { id } => one(out, format, &found(client.status(&id).await?, || format!("message {id}"))?),
        Get::Caused { id, page } => {
            let id = &id;
            let items = pages(page, |c| async move {
                found(client.caused_by(id, c.as_deref(), Some(page.limit)).await?, || format!("message {id}"))
            });
            list(out, format, &items.await?)
        }
        Get::Outcomes {
            status,
            address,
            prefix,
            since,
            until,
            handled,
            message_type,
            error_contains,
            node,
            correlation_id,
            desc,
            page,
        } => {
            let mut query = OutcomesQuery::new().prefix(prefix).limit(page.limit);
            (query.address, query.status, query.since, query.newest_first) = (address, status, since, desc);
            (query.until, query.handled, query.node) = (until, handled, node);
            (query.message_type, query.error_contains, query.correlation_id) =
                (message_type, error_contains, correlation_id);
            let query = &query;
            let items = pages(page, |c| async move {
                let query = c.into_iter().fold(query.clone(), OutcomesQuery::after);
                Ok(client.outcomes(&query).await?)
            });
            list(out, format, &items.await?)
        }
        Get::Turns { node, prefix, page } => {
            let (node, prefix) = (node.as_ref(), &prefix);
            let items =
                pages(page, |c| async move { Ok(client.turns(node, prefix, c.as_deref(), Some(page.limit)).await?) });
            list(out, format, &items.await?)
        }
        Get::Turn { actor } => {
            one(out, format, &found(client.turn(&actor).await?, || format!("running turn on actor {actor}"))?)
        }
        Get::Nodes => list(out, format, &client.nodes().await?),
        Get::Node { id } => {
            let detail = found(client.node(&id).await?, || format!("node {id}"))?;
            one(out, format, &detail)?;
            if let (Format::Table | Format::Wide, Some(settings)) = (format, &detail.node.settings) {
                write!(out, "\n{}", settings_table(settings))?;
            }
            Ok(())
        }
        Get::Workers => list(out, format, &client.workers().await?),
        Get::Worker { id } => {
            let detail = found(client.worker(&id).await?, || format!("worker {id}"))?;
            if matches!(format, Format::Json | Format::Yaml) {
                return structured(out, format, &detail);
            }
            one(out, format, &detail.worker)?;
            if detail.turns.is_empty() {
                return Ok(());
            }
            writeln!(out)?;
            list(out, format, &detail.turns)
        }
        Get::Types => list(out, format, &client.types().await?),
        Get::Watches { watcher, target, page } => {
            let (watcher, target) = (watcher.as_ref(), target.as_ref());
            let items =
                pages(
                    page,
                    |c| async move { Ok(client.watches(watcher, target, c.as_deref(), Some(page.limit)).await?) },
                );
            list(out, format, &items.await?)
        }
        Get::Type { name } => one(out, format, &found(client.get_type(&name).await?, || format!("type {name}"))?),
        Get::Projections { undeclared: true } => list(out, format, &client.undeclared_projections().await?),
        Get::Projections { undeclared: false } => {
            // One read: during a rollout two of them can be answered by nodes that declare something else.
            let projections = client.projection_list().await?;
            if !projections.undeclared.is_empty() {
                let count = projections.undeclared.len();
                eprintln!("stored and not declared by this server: {count}; `get projections --undeclared` lists them");
            }
            list(out, format, &projections.items)
        }
        Get::Rows { name, filters, desc, page } => {
            let query = filters.into_iter().fold(RowsQuery::new(), |q, (f, v)| q.filter(f, v)).limit(page.limit);
            let query = if desc { query.descending() } else { query };
            list(out, format, &rows(client, &name, query, page.all).await?)
        }
    }
}

/// The rows of the projection `name` that `query` reads, of every page when `all`. The first page of a version that is
/// not complete adds [`building`] on standard error; a `409` on a later page fails, as the pages before were of another
/// version.
async fn rows(client: &ActorClient, name: &str, query: RowsQuery, all: bool) -> anyhow::Result<Vec<ProjectedRowView>> {
    let mut items = Vec::new();
    let mut warned = false;
    let mut cursor: Option<String> = None;
    loop {
        let page = match cursor.take() {
            Some(cursor) => client.rows(name, &query.clone().after(cursor)).await,
            None => client.rows(name, &query).await,
        };
        let page = match page {
            Err(e) if e.problem().is_some_and(|p| p.problem_type == problem_types::PROJECTION_VERSION_CHANGED) => {
                bail!("projection {name} changed versions while it was read; run the command again")
            }
            page => found(page?, || format!("projection {name}"))?,
        };
        if !page.complete && !warned {
            eprintln!("{}", building(name, page.version));
            warned = true;
        }
        items.extend(page.items);
        match page.next {
            Some(next) if all => cursor = Some(next),
            _ => return Ok(items),
        }
    }
}

/// The line on standard error for a page of `version` of `name` that is not complete.
fn building(name: &str, version: u32) -> String {
    format!("version {version} of {name} is still being built: rows may be missing")
}

async fn describe_command(
    client: &ActorClient,
    describe: Describe,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let format = if format == Format::Json { Format::Json } else { Format::Yaml };
    match describe {
        Describe::Actor { actor } => {
            structured(out, format, &found(client.get_actor(&actor).await?, || format!("actor {actor}"))?)
        }
        Describe::Message { id } => {
            structured(out, format, &found(client.status(&id).await?, || format!("message {id}"))?)
        }
        Describe::Node { id } => structured(out, format, &found(client.node(&id).await?, || format!("node {id}"))?),
        Describe::Type { name } => {
            structured(out, format, &found(client.get_type(&name).await?, || format!("type {name}"))?)
        }
    }
}

fn config_command(
    command: ConfigCommand,
    server: Option<String>,
    token: Option<String>,
    name: &str,
    env: &Env,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    let path = config::path(env)?;
    let mut config = Config::load(&path)?;
    match command {
        ConfigCommand::GetContexts => {
            let rows: Vec<Vec<String>> = config
                .contexts
                .iter()
                .map(|(name, c)| {
                    let current = if config.current_context.as_ref() == Some(name) { "*" } else { "" };
                    vec![current.to_owned(), name.clone(), c.server.clone()]
                })
                .collect();
            write!(out, "{}", output::table(&["CURRENT", "NAME", "SERVER"], &rows))?;
        }
        ConfigCommand::CurrentContext => {
            let name = config
                .current_context
                .with_context(|| format!("no current context; set one with `{name} config use-context`"))?;
            writeln!(out, "{name}")?;
        }
        ConfigCommand::UseContext { name } => {
            if !config.contexts.contains_key(&name) {
                bail!("no context '{name}' in {}", path.display());
            }
            config.current_context = Some(name.clone());
            config.save(&path)?;
            writeln!(out, "switched to context {name}")?;
        }
        ConfigCommand::SetContext { name, headers } => {
            let server = server.context("set-context needs --server")?;
            // Stored trimmed, and not at all when blank, as a token is read.
            let token = config::trimmed(token.as_deref());
            let context = config::Context { server, token, headers: headers.into_iter().collect() };
            config.contexts.insert(name.clone(), context);
            config.current_context.get_or_insert_with(|| name.clone());
            config.save(&path)?;
            writeln!(out, "context {name} set in {}", path.display())?;
        }
    }
    Ok(())
}

/// The items of one page, or of every page with `--all`; `fetch` gets the cursor of the page. A page of the API that
/// holds fewer items than the limit while there are more, which a filter without an index gives, is filled from the next.
async fn pages<T, F, Fut>(page: Page, mut fetch: F) -> anyhow::Result<Vec<T>>
where
    F: FnMut(Option<String>) -> Fut,
    Fut: Future<Output = anyhow::Result<PageView<T>>>,
{
    let mut items = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let next = fetch(cursor.take()).await?;
        items.extend(next.items);
        match next.next {
            Some(next) if page.all || items.len() < page.limit => cursor = Some(next),
            _ => break,
        }
    }
    if !page.all {
        items.truncate(page.limit);
    }
    Ok(items)
}

/// `Some` as found; `None` is the error "<what> not found".
fn found<T>(value: Option<T>, what: impl FnOnce() -> String) -> anyhow::Result<T> {
    value.with_context(|| format!("{} not found", what()))
}

/// Writes one line of human output, which may name stored text.
fn say(out: &mut (dyn Write + Send), text: &str) -> anyhow::Result<()> {
    writeln!(out, "{}", output::escaped(text)).map_err(Into::into)
}

/// The result of an action: `text` for a table, `value` for JSON or YAML.
fn done(out: &mut (dyn Write + Send), format: Format, text: &str, value: serde_json::Value) -> anyhow::Result<()> {
    match format {
        Format::Table | Format::Wide => say(out, text),
        Format::Json | Format::Yaml => structured(out, format, &value),
    }
}

/// The result of a bulk action, with `what` was done to which, such as `messages cancelled`.
fn bulk_done(out: &mut (dyn Write + Send), format: Format, what: &str, response: BulkResponse) -> anyhow::Result<()> {
    done(out, format, &bulk_text(what, response.affected, response.more), json!(response))
}

fn bulk_text(what: &str, affected: u64, more: bool) -> String {
    format!("{affected} {what}{}", if more { "; more remain, run it again" } else { "" })
}

fn actors(Actors { actors, prefix, labels }: Actors) -> BulkActorsRequest {
    let addresses = (!actors.is_empty()).then_some(actors);
    BulkActorsRequest { addresses, prefix, labels: (!labels.is_empty()).then(|| Cli::labels(labels)) }
}

/// `delete actors` with a question: lists what `request` takes on `server`, asks `answer` whether to delete that, and on
/// a yes deletes those that it listed, by their addresses. One that was created since goes only below one of these, or
/// under the address of one.
async fn delete_asked(
    client: &ActorClient,
    request: BulkActorsRequest,
    server: &str,
    answer: impl AsyncFnOnce(&str) -> std::io::Result<bool>,
) -> anyhow::Result<BulkResponse> {
    let (which, addresses, more) = match request.addresses {
        Some(addresses) => {
            let addresses: BTreeSet<_> = addresses.into_iter().collect();
            (count_of(addresses.len(), "actor"), addresses.into_iter().collect(), false)
        }
        None => {
            let mut filter = ActorFilter::prefix(request.prefix.unwrap_or_default());
            filter.labels = request.labels.unwrap_or_default();
            let mut with = Vec::new();
            if !filter.prefix.is_empty() {
                with.push(format!("the prefix {}", filter.prefix));
            }
            with.extend(filter.labels.iter().map(|(name, value)| format!("the label {name}={value}")));
            let page = client.list_actors(filter, None, Some(BULK_LIMIT)).await?;
            if page.items.is_empty() {
                return Ok(BulkResponse { affected: 0, more: false });
            }
            let more = page.next.is_some();
            let count = count_of(page.items.len(), "actor");
            let count = if more { format!("the first {count} of more") } else { count };
            (format!("{count} with {}", with.join(" and ")), page.items, more)
        }
    };
    let question = format!("Delete {which} on {server}, with every descendant and all their messages? [y/N] ");
    if !answer(&question).await? {
        bail!("nothing was deleted");
    }
    let deleted = client.bulk_delete_actors(&BulkActorsRequest::addresses(addresses)).await?;
    Ok(BulkResponse { more: more || deleted.more, ..deleted })
}

/// `1 actor`, `2 actors`.
fn count_of(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// Writes `question` to `ask` and reads one line of `answer`: true for `y` or `yes`. An end of the input is a no.
fn confirmed(question: &str, answer: &mut dyn BufRead, ask: &mut dyn Write) -> std::io::Result<bool> {
    write!(ask, "{}", output::escaped(question))?;
    ask.flush()?;
    let mut line = String::new();
    answer.read_line(&mut line)?;
    Ok(matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
}

fn failures(selection: Failures) -> BulkFailuresRequest {
    let Failures { ids, address, prefix, message_type, error_contains, since, until } = selection;
    BulkFailuresRequest {
        ids: (!ids.is_empty()).then_some(ids),
        address,
        prefix,
        message_type,
        error_contains,
        since,
        until,
    }
}

fn bulk(selection: Selection) -> BulkRequest {
    BulkRequest {
        ids: (!selection.ids.is_empty()).then_some(selection.ids),
        prefix: selection.prefix,
        message_type: selection.message_type,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use axum::Router;
    use axum::extract::Request;
    use axum::http::{StatusCode, header};
    use axum::middleware::{self, Next};
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use cicada::contract::Contract;
    use cicada::prelude::*;
    use clap::Parser as _;
    use serde_json::Value;
    use tokio::net::TcpListener;

    use super::*;

    /// Runs `myapp <args>` where `local` stands for [`config::LOCAL_NODE`], with no config file; its output, or the
    /// error as the binary prints it after `error: `.
    async fn myapp(local: &str, env: &[(&str, &str)], args: &[&str]) -> Result<String, String> {
        let mut all = Env::from([("CICADA_CONFIG".to_owned(), "/nonexistent/cicada/config.toml".to_owned())]);
        all.extend(env.iter().map(|(name, value)| (name.to_string(), value.to_string())));
        let cli = Cli::try_parse_from(["myapp"].iter().chain(args)).unwrap();
        let mut out = Vec::new();
        run_or_at(cli, "myapp", true, &all, &mut out, false, local).await.map_err(|e| error_text(&e))?;
        Ok(String::from_utf8(out).unwrap())
    }

    /// Serves `router` on a free local port; its base URL.
    async fn served(router: Router) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        local
    }

    /// The API of a started node without types.
    async fn node() -> Router {
        let system = ActorSystem::builder(cicada::Store::memory()).build();
        system.start().await.unwrap();
        cicada_axum::actor_api(system)
    }

    /// The answer of `delete actors` to a yes, and what it asked, on a node whose list of actors is `listed`; the
    /// addresses that it then sent to delete.
    async fn asked(listed: usize, next: bool, args: &[&str]) -> (BulkResponse, String, Value) {
        let items: Vec<String> = (0..listed).map(|n| format!("nop/{n}")).collect();
        let page = json!({"items": items, "next": next.then_some("nop/999")});
        let list = move || async move { ([("cicada-label-filter", "applied")], axum::Json(page)) };
        let (send, mut sent) = tokio::sync::mpsc::unbounded_channel();
        let delete = move |axum::Json(body): axum::Json<Value>| async move {
            send.send(body["addresses"].clone()).unwrap();
            axum::Json(json!({"affected": 1, "more": false}))
        };
        let router = Router::new().route("/actors", get(list)).route("/actors/bulk-delete", post(delete));
        let client = ActorClient::new(served(router).await);
        let cli = Cli::try_parse_from([&["myapp", "delete", "actors"], args].concat()).unwrap();
        let Command::Delete(Delete::Actors { which, .. }) = cli.command else { panic!("delete actors") };
        let mut question = String::new();
        let answer = async |text: &str| {
            question = text.to_owned();
            Ok(true)
        };
        let deleted = delete_asked(&client, actors(which), "http://n", answer).await.unwrap();
        (deleted, question, sent.try_recv().unwrap_or_default())
    }

    /// The question of `delete actors` says which, how many and where, and a yes deletes those.
    #[tokio::test]
    async fn a_delete_of_many_actors_says_which_and_how_many() {
        let rest = "on http://n, with every descendant and all their messages? [y/N] ";
        let nops = ["--prefix", "nop/"];
        let (deleted, question, sent) = asked(0, false, &nops).await;
        assert_eq!((deleted.affected, question.as_str(), sent), (0, "", Value::Null), "nothing to ask");
        let (_, question, sent) = asked(1, false, &nops).await;
        assert_eq!(question, format!("Delete 1 actor with the prefix nop/ {rest}"));
        assert_eq!(sent, json!(["nop/0"]));
        let (deleted, question, sent) =
            asked(1000, true, &["--label", "b=2", "--label", "a=1", "--prefix", "nop/"]).await;
        let with = "the prefix nop/ and the label a=1 and the label b=2";
        assert_eq!(question, format!("Delete the first 1000 actors of more with {with} {rest}"));
        assert_eq!((sent.as_array().unwrap().len(), deleted.more), (1000, true), "more, as the list had more");
        let twice = ["--actor", "nop/1", "--actor", "nop/2", "--actor", "nop/1"];
        let (deleted, question, sent) = asked(0, false, &twice).await;
        assert_eq!(question, format!("Delete 2 actors {rest}"));
        assert_eq!((sent, deleted.more), (json!(["nop/1", "nop/2"]), false));
    }

    #[test]
    fn only_a_yes_is_a_yes() {
        for (answer, yes) in [
            ("y\n", true),
            ("YES\n", true),
            (" y \n", true),
            ("", false),
            ("\n", false),
            ("n\n", false),
            ("yeah\n", false),
        ] {
            let mut asked = Vec::new();
            assert_eq!(
                confirmed("Delete? \u{1b}[y/N] ", &mut answer.as_bytes(), &mut asked).unwrap(),
                yes,
                "{answer:?}"
            );
            assert_eq!(String::from_utf8(asked).unwrap(), "Delete? \\u{1b}[y/N] ");
        }
    }

    /// A yes is to what the question counted: an actor that is created before the answer stays.
    #[tokio::test]
    async fn an_actor_created_between_the_question_and_the_yes_is_kept() {
        let system = ActorSystem::builder(cicada::Store::memory()).build();
        let contract = Contract::new("nop".parse().unwrap(), json!({"type": "object"}), BTreeMap::new());
        let _ = system.register_contract(&contract).await.unwrap();
        let client = ActorClient::new(served(cicada_axum::actor_api(system)).await);
        let create = async |address: &str| {
            assert!(client.create_actor(&address.parse().unwrap(), json!({})).await.unwrap().created);
        };
        create("nop/1").await;
        create("nop/3").await;
        let nops = || BulkActorsRequest::prefix("nop/");
        let kept = delete_asked(&client, nops(), "http://n", async |_: &str| Ok(false)).await.unwrap_err();
        assert_eq!(kept.to_string(), "nothing was deleted");
        let answer = async |question: &str| {
            assert!(question.starts_with("Delete 2 actors "), "{question}");
            create("nop/2").await;
            Ok(true)
        };
        let deleted = delete_asked(&client, nops(), "http://n", answer).await.unwrap();
        assert_eq!(deleted, BulkResponse { affected: 2, more: false });
        let left = client.list_actors(ActorFilter::new(), None, None).await.unwrap().items;
        assert_eq!(left, ["nop/2".parse().unwrap()]);
    }

    #[tokio::test]
    async fn without_a_server_the_commands_use_the_local_node() {
        let local = served(node().await).await;

        assert_eq!(myapp(&local, &[], &["get", "actors"]).await.unwrap(), "ADDRESS  TYPE  KEY\n");
        assert_eq!(myapp(&local, &[], &["health"]).await.unwrap(), format!("{local} is healthy\n"));
    }

    /// A node that takes only the token `t1`.
    async fn node_with_a_token() -> String {
        let check = middleware::from_fn(|request: Request, next: Next| async move {
            match request.headers().get(header::AUTHORIZATION) {
                Some(value) if value == "Bearer t1" => next.run(request).await,
                _ => StatusCode::UNAUTHORIZED.into_response(),
            }
        });
        served(node().await.layer(check)).await
    }

    #[tokio::test]
    async fn the_token_of_the_environment_does_not_go_to_a_server_that_nobody_named() {
        let local = node_with_a_token().await;
        let token = [("CICADA_TOKEN", "t1")];
        assert_eq!(
            myapp(&local, &token, &["get", "actors"]).await.unwrap_err(),
            format!(
                "no server is named and {local} wants a token: name the server with --server or CICADA_SERVER to send it \
                 CICADA_TOKEN, or pass --token"
            )
        );
        let named = myapp("http://127.0.0.1:1", &token, &["--server", &local, "get", "actors"]).await;
        assert_eq!(named.unwrap(), "ADDRESS  TYPE  KEY\n");
    }

    #[tokio::test]
    async fn a_token_on_the_command_line_goes_to_the_local_node() {
        let local = node_with_a_token().await;
        let env = [("CICADA_TOKEN", "other")];
        assert_eq!(myapp(&local, &env, &["--token", "t1", "get", "actors"]).await.unwrap(), "ADDRESS  TYPE  KEY\n");
        let refused = myapp(&local, &env, &["--token", "wrong", "get", "actors"]).await.unwrap_err();
        assert_eq!(refused, format!("no server is named, so the command went to {local}: 401 Unauthorized"));
    }

    /// The second program answers `GET /health`, as many do, so only the command itself finds out.
    #[tokio::test]
    async fn another_program_at_the_local_address_is_named_in_the_error() {
        for router in [Router::new(), Router::new().route("/health", get(|| async { "fine" }))] {
            let local = served(router).await;
            let error = myapp(&local, &[], &["get", "actors"]).await.unwrap_err();
            assert_eq!(error, format!("no server is named, so the command went to {local}: 404 Not Found"));
        }
        let local = served(node().await).await;
        let own = myapp(&local, &[], &["get", "actor", "counter/a"]).await.unwrap_err();
        assert_eq!(own, "actor counter/a not found", "an answer of a node stays as it is");
        let own = myapp(&local, &[], &["create", "actor", "counter/a", "--state", "{}"]).await.unwrap_err();
        assert!(own.starts_with("404 No such actor type"), "{own}");
    }

    /// Port 1 of the loopback address refuses every connection.
    #[tokio::test]
    async fn without_a_server_and_a_local_node_the_error_names_dev_and_the_flag() {
        let nobody = "http://127.0.0.1:1";
        let error = myapp(nobody, &[], &["get", "actors"]).await.unwrap_err();
        assert_eq!(
            error,
            "no server is named and http://127.0.0.1:1 does not answer: start a node with `myapp dev`, or pass --server"
        );
        let cli = Cli::try_parse_from(["cicada", "health"]).unwrap();
        let env = Env::from([("CICADA_CONFIG".to_owned(), "/nonexistent/cicada/config.toml".to_owned())]);
        let plain =
            run_or_at(cli, "cicada", false, &env, &mut Vec::new(), false, nobody).await.unwrap_err().to_string();
        assert!(plain.ends_with("start a node with your app's `dev`, or pass --server"), "{plain}");

        for (env, args) in
            [(&[][..], &["--server", nobody, "get", "actors"][..]), (&[("CICADA_SERVER", nobody)], &["get", "actors"])]
        {
            let error = myapp("http://127.0.0.1:2", env, args).await.unwrap_err();
            assert!(error.starts_with("HTTP request failed"), "a server that somebody named: {error}");
        }
    }

    /// A page of the API that is short, or empty, while there are more is filled from the next ones, up to the limit.
    #[tokio::test]
    async fn a_short_page_is_filled_from_the_next() {
        let served: [&[i32]; 5] = [&[1], &[], &[2, 3], &[4], &[5]];
        for (limit, all, expected) in [
            (2, false, vec![1, 2]),
            (3, false, vec![1, 2, 3]),
            (9, false, vec![1, 2, 3, 4, 5]),
            (2, true, vec![1, 2, 3, 4, 5]),
        ] {
            let items = pages(Page { limit, all }, |c| async move {
                let at = c.map_or(0, |c| c.parse::<usize>().unwrap());
                let next = (at + 1 < served.len()).then(|| (at + 1).to_string());
                Ok(PageView { items: served[at].to_vec(), next })
            });
            assert_eq!(items.await.unwrap(), expected, "limit {limit}, all {all}");
        }
    }

    /// Decision 3: the line on standard error for a page of a version still being built.
    #[test]
    fn a_page_not_complete_says_which_version_is_still_being_built() {
        assert_eq!(building("runs", 2), "version 2 of runs is still being built: rows may be missing");
    }
}
