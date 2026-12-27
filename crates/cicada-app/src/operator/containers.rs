//! `get containers` and `get container` (ADR 0132), `logs` (ADR 0138), and `get files` and `download` (ADR 0141), on
//! the container routes of the server.

use std::borrow::Cow;
use std::fs::File;
use std::future::poll_fn;
use std::io::{self, Write};
use std::path::{Component, Path};

use anyhow::{Context, bail};
use cicada::ActorAddress;
use cicada::api::containers::{
    ContainerFileListView, ContainerFileView, ContainerLogLine, ContainerLogSource, ContainerLogStream,
    ContainerSummaryView,
};
use cicada::api::problem_types;
use cicada::time::format_instant;
use cicada_client::{ActorClient, ClientError, ContainerFile, ContainerLogEvent, ContainerLogQuery, ContainersQuery};
use tempfile::NamedTempFile;

use super::{done, found, kept_list};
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

/// `get files`; a line on standard error says what the list leaves out.
pub(super) async fn files(client: &ActorClient, job: &ActorAddress) -> anyhow::Result<Vec<ContainerFileView>> {
    let list = client.list_container_files(job).await.map_err(routes_missing)?;
    let list = found(list, || format!("container job {job}"))?;
    if let Some(note) = missing_files(&list) {
        eprintln!("{note}");
    }
    Ok(list.items)
}

/// Why `list` is empty or can still grow.
fn missing_files(list: &ContainerFileListView) -> Option<&'static str> {
    match list {
        ContainerFileListView { stored: false, .. } => {
            Some("no files of the job are kept: the server has no output store for it, or the job stored nothing in it")
        }
        ContainerFileListView { complete: false, .. } => {
            Some("the job has not ended, and its files are stored at its end")
        }
        ContainerFileListView { items, .. } if items.is_empty() => {
            Some("the job left no files, or they are in an output store that the server does not read")
        }
        _ => None,
    }
}

/// `download`: the file at `path` in the container goes to `to`, or under its own name into the current folder.
pub(super) async fn download(
    client: &ActorClient,
    job: &ActorAddress,
    path: &str,
    to: Option<&Path>,
    force: bool,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let open = async || -> anyhow::Result<ContainerFile> {
        let file = client.download_container_file(job, path).await.map_err(routes_missing)?;
        found(file, || format!("file {path} of container job {job}"))
    };
    if to == Some(Path::new("-")) {
        return match copy(&mut open().await?, out).await {
            // A reader that has enough, such as `head`.
            Err(e) if e.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe) => Ok(()),
            copied => copied.map(|_| ()),
        };
    }
    let to = match to {
        Some(file) if !file.is_dir() => file.to_owned(),
        folder => {
            let name = plain_name(path).with_context(|| format!("{path} names no file here; name one with --to"))?;
            folder.map_or_else(|| name.into(), |folder| folder.join(name))
        }
    };
    let (shown, there) = (to.display(), || format!("{} is there already; --force replaces it", to.display()));
    if !force && to.symlink_metadata().is_ok() {
        bail!(there());
    }
    let mut file = open().await?;
    // Next to its place, so that it gets there whole or not at all.
    let folder = to.parent().filter(|folder| !folder.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let stopped = crate::shutdown_signal(); // from here on a signal does not end the process with the part left behind
    let mut part = new_file(folder).with_context(|| format!("cannot write into {}", folder.display()))?;
    let size = tokio::select! {
        copied = copy(&mut file, &mut part) => copied,
        () = stopped => Err(anyhow::anyhow!("interrupted")),
    };
    let size = size.with_context(|| format!("{shown} is not saved"))?;
    let kept = if force { part.persist(&to).map(drop).map_err(|e| e.error) } else { keep_new(part, &to) };
    match kept {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => bail!(there()),
        Err(e) => return Err(e).with_context(|| format!("cannot write {shown}")),
    }
    saved(out, format, path, size, &to)
}

/// Says that the file at `path` in the container is saved as `to`, whose name need not be UTF-8.
fn saved(out: &mut (dyn Write + Send), format: Format, path: &str, size: u64, to: &Path) -> anyhow::Result<()> {
    let to = to.display().to_string();
    let value = serde_json::json!({ "path": path, "size": size, "savedTo": to });
    done(out, format, &format!("saved {to} ({size} bytes)"), value)
}

/// The last part of `path` in a container, when it is no more than the name of a file on this machine too.
fn plain_name(path: &str) -> Option<&str> {
    let name = path.trim_end_matches('/').rsplit('/').next()?;
    let mut parts = Path::new(name).components();
    let plain = matches!((parts.next(), parts.next()), (Some(Component::Normal(part)), None) if part == name);
    plain.then_some(name)
}

/// Gives `part` the name `to`, which nothing has yet.
fn keep_new(part: NamedTempFile, to: &Path) -> io::Result<()> {
    match part.persist_noclobber(to) {
        Ok(_) => Ok(()),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => Err(e.error),
        Err(e) => take_name(e.file, to),
    }
}

/// [`keep_new`] on a disk that can neither rename without replacing nor link, such as exFAT: takes the name with an
/// empty file first, and replaces that one.
fn take_name(part: NamedTempFile, to: &Path) -> io::Result<()> {
    File::create_new(to)?;
    part.persist(to).map(drop).map_err(|e| {
        let _ = std::fs::remove_file(to);
        e.error
    })
}

/// A file in `folder` that is deleted unless it is kept, with the permissions of any new file of the user.
fn new_file(folder: &Path) -> io::Result<NamedTempFile> {
    let mut file = tempfile::Builder::new();
    file.prefix(".cicada-download-");
    #[cfg(unix)]
    file.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666)); // less the umask
    file.tempfile_in(folder)
}

/// Writes the rest of `file` to `out`, and gives its size.
async fn copy(file: &mut ContainerFile, out: &mut (dyn Write + Send)) -> anyhow::Result<u64> {
    let mut size = 0;
    while let Some(part) = file.chunk().await? {
        out.write_all(&part)?;
        size += part.len() as u64;
    }
    out.flush()?;
    Ok(size)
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
    fn only_a_plain_part_of_a_path_names_the_file_here() {
        for (path, name) in [("/out/a.txt", "a.txt"), ("/out/sub/", "sub"), ("a \"b\" é", "a \"b\" é"), ("/..a", "..a")]
        {
            assert_eq!(plain_name(path), Some(name), "{path}");
        }
        for path in ["/", "", "/out/..", "/out/."] {
            assert_eq!(plain_name(path), None, "{path}");
        }
        #[cfg(windows)]
        for path in ["/out/C:a.txt", "/out/C:", r"/out/..\a.txt", r"/out/sub\a.txt", r"/out/\\host\share"] {
            assert_eq!(plain_name(path), None, "{path}");
        }
    }

    /// On the function alone, as macOS makes no such file.
    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_utf_8_is_shown_as_text() {
        let to: &Path = Path::new(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"caf\xe9.txt"));
        let printed = |format| {
            let mut out = Vec::new();
            saved(&mut out, format, "/out/a.txt", 5, to).unwrap();
            String::from_utf8(out).unwrap()
        };
        assert_eq!(printed(Format::Table), "saved caf\u{fffd}.txt (5 bytes)\n");
        let value: serde_json::Value = serde_json::from_str(&printed(Format::Json)).unwrap();
        assert_eq!(value["savedTo"], "caf\u{fffd}.txt");
    }

    /// The way for a disk without an exclusive rename and without links, which a test cannot count on to be there.
    #[test]
    fn a_file_takes_a_free_name_alone_and_leaves_none_when_it_fails() {
        let folder = tempfile::tempdir().unwrap();
        let to = folder.path().join("a.txt");
        let part = |text: &str| {
            let mut part = new_file(folder.path()).unwrap();
            part.write_all(text.as_bytes()).unwrap();
            part
        };
        for keep in [keep_new, take_name] {
            keep(part("one"), &to).unwrap();
            assert_eq!(keep(part("two"), &to).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
            assert_eq!(std::fs::read(&to).unwrap(), b"one");
            std::fs::remove_file(&to).unwrap();
        }
        let lost = part("three");
        std::fs::remove_file(lost.path()).unwrap();
        assert_eq!(take_name(lost, &to).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0, "neither the name nor a part is left");
    }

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
