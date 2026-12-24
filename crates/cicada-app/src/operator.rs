//! The operator commands: one parsed [`Cli`] run against a node over HTTP, through [`ActorClient`].

use std::io::Write;
use std::time::Duration;

use anyhow::{Context as _, bail};
use cicada::api::{BulkRequest, PageView, ProjectedRowView, problem_types};
use cicada::projection::RemoveProjectionResult;
use cicada::store::RemoveTypeResult;
use cicada::time::format_instant;
use cicada::{ActorFilter, CreateOptions, SendOptions};
use cicada_client::{ActorClient, CancelOutcome, RowsQuery};
use serde_json::json;

use crate::Env;
use crate::cli::{
    Cancel, Cli, Command, ConfigCommand, Create, Delete, Describe, Get, Page, Retry, Selection, WatchArgs,
};
use crate::config::{self, Config, Overrides};
use crate::output::{self, Format, list, one, structured};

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

/// Runs `cli` with the environment `env`, writing results to `out`; `name` is the binary as it was called, for the
/// hints. Any error means exit code 1.
pub(crate) async fn run(cli: Cli, name: &str, env: &Env, out: &mut (dyn Write + Send)) -> anyhow::Result<()> {
    if let Command::Config(command) = cli.command {
        return config_command(command, cli.server, cli.token, name, env, out);
    }
    let flags = Overrides { context: cli.context, server: cli.server, token: cli.token };
    let target = config::resolve(&flags, env, &Config::load(&config::path(env)?)?, name)?;
    #[cfg(feature = "tui")]
    if let Command::Tui = cli.command {
        return crate::tui::run(target).await;
    }
    let client = target.client(TIMEOUT)?;
    let format = cli.output.unwrap_or(Format::Table);
    match cli.command {
        Command::Get(get) => get_command(&client, get, format, out).await,
        Command::Describe(describe) => {
            describe_command(&client, describe, cli.output.unwrap_or(Format::Yaml), out).await
        }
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
        Command::Send(args) => {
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
            let receipt = client.send_message(&args.actor, &args.message_type, args.payload, options).await?;
            let due = receipt.deliver_at.map(format_instant);
            let text = match (&due, receipt.duplicate) {
                (_, true) => format!("message {} already accepted", receipt.id),
                (Some(due), false) => format!("message {} sent, due {due}", receipt.id),
                (None, false) => format!("message {} sent", receipt.id),
            };
            done(out, format, &text, json!({"id": receipt.id, "deliverAt": due, "duplicate": receipt.duplicate}))
        }
        Command::Cancel(Cancel::Message { id }) => match client.cancel(&id).await? {
            CancelOutcome::Cancelled => say(out, &format!("message {id} cancelled")),
            CancelOutcome::Running => bail!("message {id} is running; stop its turn with `{name} cancel turn`"),
            CancelOutcome::AlreadyFinished => bail!("message {id} has already finished"),
            CancelOutcome::NotFound => bail!("message {id} not found"),
        },
        Command::Cancel(Cancel::Messages(selection)) => {
            let response = client.bulk_cancel(&bulk(selection)).await?;
            let more = if response.more { "; more remain, run it again" } else { "" };
            done(out, format, &format!("{} messages cancelled{more}", response.affected), json!(response))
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
            let response = client.bulk_retry(&bulk(selection)).await?;
            let more = if response.more { "; more remain, run it again" } else { "" };
            done(out, format, &format!("{} messages retried{more}", response.affected), json!(response))
        }
        Command::DeliverNow { id } => {
            let message = found(client.deliver_now(&id).await?, || format!("message {id}"))?;
            done(out, format, &format!("message {id} due now"), json!(message))
        }
        Command::Pause { actor } => {
            found(client.pause_mailbox(&actor).await?.then_some(()), || format!("actor {actor}"))?;
            say(out, &format!("actor {actor} paused"))
        }
        Command::Resume { actor } => {
            found(client.resume_mailbox(&actor).await?.then_some(()), || format!("actor {actor}"))?;
            say(out, &format!("actor {actor} resumed"))
        }
        Command::Purge { actor } => {
            let purged = found(client.purge_mailbox(&actor).await?, || format!("actor {actor}"))?;
            done(out, format, &format!("{purged} messages of actor {actor} purged"), json!({"purged": purged}))
        }
        Command::Stats { prefix } => one(out, format, &client.stats(&prefix).await?),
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

// The closures given to `pages` copy references into `async move` blocks: the future of a command must be `Send`, which
// the compiler cannot prove for an async closure that borrows.
async fn get_command(
    client: &ActorClient,
    get: Get,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    match get {
        Get::Actors { prefix, labels, page } => {
            let filter = Cli::labels(labels).into_iter().fold(ActorFilter::prefix(prefix), |f, (n, v)| f.label(n, v));
            let filter = &filter;
            let items = pages(page, |c| async move {
                Ok(client.list_actors(filter.clone(), c.as_deref(), Some(page.limit)).await?)
            });
            list(out, format, &items.await?)
        }
        Get::Actor { actor } => one(out, format, &found(client.get_actor(&actor).await?, || format!("actor {actor}"))?),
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
        Get::Messages { prefix, page } => {
            let prefix = &prefix;
            let items =
                pages(page, |c| async move { Ok(client.list_pending(prefix, c.as_deref(), Some(page.limit)).await?) });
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
        Get::Outcomes { status, prefix, since, page } => {
            let prefix = &prefix;
            let items = pages(page, |c| async move {
                Ok(client.outcomes(status, prefix, since, c.as_deref(), Some(page.limit)).await?)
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
        Get::Node { id } => one(out, format, &found(client.node(&id).await?, || format!("node {id}"))?),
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
        Get::Projections => list(out, format, &client.projections().await?),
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

/// The items of one page, or of every page with `--all`; `fetch` gets the cursor of the page.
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
            Some(next) if page.all => cursor = Some(next),
            _ => return Ok(items),
        }
    }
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

fn bulk(selection: Selection) -> BulkRequest {
    BulkRequest {
        ids: (!selection.ids.is_empty()).then_some(selection.ids),
        prefix: selection.prefix,
        message_type: selection.message_type,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decision 3: the line on standard error for a page of a version still being built.
    #[test]
    fn a_page_not_complete_says_which_version_is_still_being_built() {
        assert_eq!(building("runs", 2), "version 2 of runs is still being built: rows may be missing");
    }
}
