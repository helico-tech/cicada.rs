//! `get containers` and `get container` (ADR 0132) and `logs` (ADR 0138), on the container routes of the server.

use std::borrow::Cow;
use std::future::poll_fn;
use std::io::{self, Write};

use cicada::ActorAddress;
use cicada::api::containers::{ContainerLogLine, ContainerLogSource, ContainerLogStream, ContainerSummaryView};
use cicada::api::problem_types;
use cicada::time::format_instant;
use cicada_client::{ActorClient, ClientError, ContainerLogEvent, ContainerLogQuery, ContainersQuery};

use super::{found, kept_list};
use crate::cli::Page;
use crate::output::{Format, escaped_program, one, structured};

/// What to do about a server without the container routes.
const NO_LIST: &str = "the server has no list of container jobs; its app adds it with `App::routes` on \
                       `cicada::containers::ContainerRoutes` and `App::project(cicada::containers::ContainerJobs)`, \
                       from 0.42.0 on";

/// `get containers`: the jobs that `query` finds, up to the limit of `page`, or all.
pub(super) async fn list(
    client: &ActorClient,
    query: ContainersQuery,
    page: Page,
) -> anyhow::Result<Vec<ContainerSummaryView>> {
    let query = &query;
    kept_list("container jobs", NO_LIST, page, |cursor, limit| async move {
        let query = cursor.into_iter().fold(query.clone().limit(limit), ContainersQuery::after);
        let next = client.list_containers(&query).await?;
        Ok((next.items, next.next, next.complete))
    })
    .await
}

/// `get container`.
pub(super) async fn get(
    client: &ActorClient,
    job: &ActorAddress,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let view = client.get_container(job).await.map_err(routes_missing)?;
    one(out, format, &found(view, || format!("container job {job}"))?)
}

/// `logs`: the lines so far, or those after them too when it follows, up to the end of the job. A reader of the output
/// that has enough, such as `head`, ends it too.
pub(super) async fn logs(
    client: &ActorClient,
    job: &ActorAddress,
    follow: bool,
    tail: Option<u32>,
    mut printer: LogPrinter<'_>,
) -> anyhow::Result<()> {
    match print_log(client, job, follow, tail, &mut printer).await {
        Err(e) if e.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe) => Ok(()),
        printed => printed,
    }
}

async fn print_log(
    client: &ActorClient,
    job: &ActorAddress,
    follow: bool,
    tail: Option<u32>,
    printer: &mut LogPrinter<'_>,
) -> anyhow::Result<()> {
    let mut query = tail.into_iter().fold(ContainerLogQuery::new(), ContainerLogQuery::tail);
    let absent = || format!("container job {job}");
    // The lines from the end of the job, which have no position.
    let mut kept = 0;
    if !follow {
        loop {
            let page = client.read_container_log(job, &query).await.map_err(routes_missing)?;
            let page = found(page, absent)?;
            page.items.iter().try_for_each(|line| printer.line(line))?;
            kept += page.items.iter().filter(|line| line.position.is_none()).count();
            let Some(next) = page.next else {
                if page.source == ContainerLogSource::None && !page.ended {
                    eprintln!("{NO_LOG}");
                }
                warn_missing(page.cut, kept, tail);
                return Ok(());
            };
            query = ContainerLogQuery::new().after(next);
        }
    }
    let mut log = found(client.follow_container_log(job, &query).await.map_err(routes_missing)?, absent)?;
    let mut told = false;
    while let Some(event) = poll_fn(|cx| log.as_mut().poll_next(cx)).await {
        match event? {
            ContainerLogEvent::Line(line) => {
                printer.line(&line)?;
                printer.out.flush()?;
                kept += usize::from(line.position.is_none());
            }
            // Once, as each new connection tells its source again.
            ContainerLogEvent::Source(origin) if origin.source == ContainerLogSource::None && !told => {
                told = true;
                let wait = origin.pinned_to.map(|node| format!(" (it runs on {node} alone)")).unwrap_or_default();
                eprintln!("{NO_LOG}; waiting for it{wait}");
            }
            ContainerLogEvent::End(end) => warn_missing(end.cut, kept, tail),
            _ => {}
        }
    }
    Ok(())
}

const NO_LOG: &str = "the server has no log of the job yet: its container was not made, or it runs where the server \
                      does not reach it and its log is not stored";

/// Says what of the log can be missing: the lines after the last one of a log that is `cut`, or those before the `kept`
/// ones from the end of the job, when they are fewer than the `tail` that was asked for.
fn warn_missing(cut: bool, kept: usize, tail: Option<u32>) {
    if cut {
        eprintln!("lines after the last one can be missing: the server has no more of the log than this");
    }
    if kept > 0 && tail.is_none_or(|tail| kept < tail as usize) {
        eprintln!("lines before the first one can be missing: the server has only the last lines, from the job's end");
    }
}

/// Where the lines of a log go, and how.
pub(super) struct LogPrinter<'a> {
    pub format: Format,
    /// Whether `out` is a terminal, which a line may not drive.
    pub terminal: bool,
    pub out: &'a mut (dyn Write + Send),
}

impl LogPrinter<'_> {
    /// Writes one line: as the container wrote it, with its colours, or one object of a stream of them. A terminal gets
    /// the other control characters escaped.
    fn line(&mut self, line: &ContainerLogLine) -> anyhow::Result<()> {
        let text = if self.terminal { Cow::Owned(escaped_program(&line.text)) } else { Cow::Borrowed(&*line.text) };
        match self.format {
            Format::Table => writeln!(self.out, "{text}")?,
            Format::Wide => {
                let time = line.time.map(format_instant).unwrap_or_default();
                let stream = match line.stream {
                    Some(ContainerLogStream::Out) => "out",
                    Some(ContainerLogStream::Err) => "err",
                    None => "",
                };
                writeln!(self.out, "{time:24} {stream:3} {text}")?;
            }
            Format::Json => writeln!(self.out, "{}", serde_json::to_string(line)?)?,
            // An item of a list, so that all lines together are one list.
            Format::Yaml => structured(self.out, self.format, std::slice::from_ref(line))?,
        }
        Ok(())
    }
}

/// `error` of a call to a container route, with what to do about a server without it.
fn routes_missing(error: ClientError) -> anyhow::Error {
    let missing = error.problem().is_some_and(|p| p.status == 404 && p.problem_type != problem_types::NO_SUCH_TYPE);
    let error = anyhow::Error::from(error);
    if missing { error.context(NO_ROUTES) } else { error }
}

const NO_ROUTES: &str = "the server has no container routes; its app adds them with `App::routes` on \
                         `cicada::containers::ContainerRoutes`";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_cannot_drive_a_terminal() {
        let line: ContainerLogLine = serde_json::from_value(serde_json::json!({
            "text": "\u{1b}[31mred\u{1b}[0m\t\u{1b}[2J", "stream": "out", "time": null, "position": "1."
        }))
        .unwrap();
        let printed = |format, terminal| {
            let mut out = Vec::new();
            LogPrinter { format, terminal, out: &mut out }.line(&line).unwrap();
            String::from_utf8(out).unwrap()
        };
        let safe = "\u{1b}[31mred\u{1b}[0m\t\\u{1b}[2J\n";
        assert_eq!(printed(Format::Table, true), safe);
        assert_eq!(printed(Format::Wide, true), format!("{:24} out {safe}", ""));
        assert_eq!(printed(Format::Table, false), "\u{1b}[31mred\u{1b}[0m\t\u{1b}[2J\n", "a pipe gets it unchanged");
        assert_eq!(printed(Format::Json, true), printed(Format::Json, false));
    }
}
