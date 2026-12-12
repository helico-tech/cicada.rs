//! The [`Harness`] trait, what a run gives it and what it answers, and the process loop the harnesses share.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::pin::{Pin, pin};
use std::process::Stdio;

use async_trait::async_trait;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Child;

use crate::{Draft, EventBody, EventSink, HarnessError, Usage};

/// An agent program that a run drives: it runs the program to the end in a prepared folder and emits its events as
/// they happen.
///
/// Every harness emits `started` as soon as its program has started, and `ended` last, after it exited, also when it
/// exited before its first line. A program that cannot start emits nothing and returns [`HarnessError::Start`]; a
/// failed emit kills the program and returns that error. The program gets the prompt on stdin, which is then closed,
/// also when the program exits before it read the whole prompt, and is killed when the future of `run` is dropped. On
/// Unix the program runs in a process group of its own, and the harness kills the whole group once the program has
/// exited, and when the run fails or is dropped, so what the program started does not outlive it; the output left in
/// its pipes is still read. A process that starts a session of its own leaves the group and is not reached; while it
/// holds the program's stdout or stderr open, the run waits for it.
#[async_trait]
pub trait Harness: Send + Sync {
    /// The harness's name, as `started.program` spells it: `claudeCode` or `command`.
    fn name(&self) -> &'static str;

    /// Runs the program to the end.
    async fn run(&self, ctx: &RunContext, events: &mut dyn EventSink) -> Result<HarnessEnd, HarnessError>;
}

/// What a run gives its harness: the folder to run in, the prompt, and the changes to the program's environment.
///
/// ```
/// use cicada_sandbox::RunContext;
///
/// let ctx = RunContext::new("/work", "Fix the failing test.").env("NO_COLOR", "1").env_remove("ANTHROPIC_AUTH_TOKEN");
/// assert_eq!(ctx.env["NO_COLOR"], "1");
/// assert!(ctx.env_remove.contains("ANTHROPIC_AUTH_TOKEN"));
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RunContext {
    /// The folder the program runs in.
    pub dir: PathBuf,
    /// The prompt, written to the program's stdin.
    pub prompt: String,
    /// Environment variables added to the program's own, over one of the same name.
    pub env: BTreeMap<String, String>,
    /// Environment variables taken out of the program's own; one in [`env`](Self::env) too is set.
    pub env_remove: BTreeSet<String>,
}

impl RunContext {
    /// A run in `dir` with `prompt` and the runner's own environment.
    pub fn new(dir: impl Into<PathBuf>, prompt: impl Into<String>) -> Self {
        RunContext { dir: dir.into(), prompt: prompt.into(), env: BTreeMap::new(), env_remove: BTreeSet::new() }
    }

    /// Adds an environment variable.
    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(name.into(), value.into());
        self
    }

    /// Takes an environment variable out of the program's.
    pub fn env_remove(mut self, name: impl Into<String>) -> Self {
        self.env_remove.insert(name.into());
        self
    }
}

/// How a program ended, as its harness read it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HarnessEnd {
    /// The exit code; none when a signal ended the program.
    pub exit_code: Option<i32>,
    /// The program's session id, when it gives one.
    pub session: Option<String>,
    /// The model the program used, when it says.
    pub model: Option<String>,
    /// The run's usage, when the program reports it.
    pub usage: Option<Usage>,
    /// Why the program ended, in its own words, such as `success` or `error_max_turns`.
    pub reason: Option<String>,
}

impl HarnessEnd {
    /// The `ended` event of this end.
    pub fn ended(&self) -> Draft {
        Draft::new(EventBody::Ended {
            exit_code: self.exit_code,
            reason: self.reason.clone(),
            session: self.session.clone(),
            model: self.model.clone(),
        })
    }
}

/// A line of the program's output, without its line end, read as lossy UTF-8.
pub(crate) enum Line {
    /// From stdout.
    Out(String),
    /// From stderr.
    Err(String),
}

/// Starts `program` with `args` in the run's folder, emits `started {program: name}`, writes the prompt to its stdin
/// and closes it, hands each output line to `on_line`, and returns the exit code once the program exited and both
/// streams ended. When the program exits, the prompt's writer is dropped, unfinished or not. On Unix the program runs
/// in a process group of its own, which is killed once the program has exited (on Linux before it is reaped), and
/// when the run fails or is dropped; the rest of the output is then read to its end. Elsewhere only the program is
/// killed, on an error or a drop.
pub(crate) async fn run_program(
    name: &'static str,
    program: &str,
    args: &[String],
    ctx: &RunContext,
    events: &mut dyn EventSink,
    on_line: impl FnMut(Line, &mut dyn EventSink) -> Result<(), HarnessError>,
) -> Result<Option<i32>, HarnessError> {
    let mut command = tokio::process::Command::new(program);
    for name in &ctx.env_remove {
        command.env_remove(name);
    }
    command
        .args(args)
        .current_dir(&ctx.dir)
        .envs(&ctx.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn().map_err(|source| HarnessError::Start { program: program.to_owned(), source })?;
    let mut group = Group::of(&child);
    let result = drive(&mut child, &mut group, name, ctx, events, on_line).await;
    group.kill();
    group.disarm();
    if result.is_err() {
        // Already exited or already killed: nothing more to stop.
        let _ = child.kill().await;
    }
    result
}

/// The program's process group, killed by [`Group::kill`] until disarmed, and when the guard is dropped with the run's
/// future.
struct Group {
    /// The group's id, the program's process id; none once disarmed or gone, or where groups are not used.
    #[cfg(unix)]
    id: Option<nix::unistd::Pid>,
}

impl Group {
    #[cfg_attr(not(unix), allow(unused_variables))]
    fn of(child: &Child) -> Self {
        Group {
            #[cfg(unix)]
            id: child.id().and_then(|id| i32::try_from(id).ok()).map(nix::unistd::Pid::from_raw),
        }
    }

    /// Sends SIGKILL to every process of the group. A group that is gone is not an error: it disarms the guard.
    fn kill(&mut self) {
        #[cfg(unix)]
        if let Some(id) = self.id
            && nix::sys::signal::killpg(id, nix::sys::signal::Signal::SIGKILL) == Err(nix::errno::Errno::ESRCH)
        {
            self.id = None;
        }
    }

    /// Whether a kill still reaches the group.
    fn is_armed(&self) -> bool {
        #[cfg(unix)]
        return self.id.is_some();
        #[cfg(not(unix))]
        false
    }

    /// Kills no more, before the program is reaped, so a later kill cannot reach a group that reused the id.
    fn disarm(&mut self) {
        #[cfg(unix)]
        {
            self.id = None;
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
    }
}

async fn drive(
    child: &mut Child,
    group: &mut Group,
    name: &'static str,
    ctx: &RunContext,
    events: &mut dyn EventSink,
    mut on_line: impl FnMut(Line, &mut dyn EventSink) -> Result<(), HarnessError>,
) -> Result<Option<i32>, HarnessError> {
    events.emit(Draft::new(EventBody::Started { program: name.to_owned() }))?;
    let stdin = child.stdin.take();
    let mut write_prompt: Pin<Box<dyn Future<Output = io::Result<()>> + Send + '_>> = Box::pin(async move {
        let Some(mut stdin) = stdin else { return Ok(()) };
        match stdin.write_all(ctx.prompt.as_bytes()).await {
            // The program exited, or closed its stdin, without reading the whole prompt: its output tells why.
            Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(()),
            result => result,
        }
        // `stdin` is dropped here, which closes it.
    });
    let mut out = child.stdout.take().map(BufReader::new);
    let mut err = child.stderr.take().map(BufReader::new);
    let (mut out_buf, mut err_buf) = (Vec::new(), Vec::new());
    let mut writing = true;
    {
        let mut exited = pin!(exited(child));
        loop {
            tokio::select! {
                written = &mut write_prompt, if writing => {
                    writing = false;
                    written?;
                }
                line = next_line(&mut out, &mut out_buf), if out.is_some() => match line? {
                    Some(line) => on_line(Line::Out(line), events)?,
                    None => out = None,
                },
                line = next_line(&mut err, &mut err_buf), if err.is_some() => match line? {
                    Some(line) => on_line(Line::Err(line), events)?,
                    None => err = None,
                },
                exit = &mut exited => {
                    exit?;
                    break;
                }
            }
        }
    }
    // The program has exited: drop the prompt's writer, so a process it left that holds stdin without reading cannot
    // hang the run, and kill what it left before the rest of its output is read. The kill is repeated while the output
    // is open: a process that was forking during a kill can miss it (macOS).
    drop(write_prompt);
    let mut again = tokio::time::interval(std::time::Duration::from_millis(50));
    while out.is_some() || err.is_some() {
        tokio::select! {
            _ = again.tick(), if group.is_armed() => group.kill(),
            line = next_line(&mut out, &mut out_buf), if out.is_some() => match line? {
                Some(line) => on_line(Line::Out(line), events)?,
                None => out = None,
            },
            line = next_line(&mut err, &mut err_buf), if err.is_some() => match line? {
                Some(line) => on_line(Line::Err(line), events)?,
                None => err = None,
            },
        }
    }
    group.kill();
    group.disarm();
    Ok(child.wait().await?.code())
}

/// Waits until the program has exited. On Linux it leaves the program unreaped (`waitid` with `WNOWAIT`, polled every
/// 10 ms), so that its id, which is its group's, cannot be reused before the group is killed; elsewhere it reaps it.
async fn exited(child: &mut Child) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Some(pid) = child.id().and_then(|id| i32::try_from(id).ok()) {
        use nix::sys::wait::{Id, WaitPidFlag, WaitStatus, waitid};
        let flags = WaitPidFlag::WEXITED | WaitPidFlag::WNOWAIT | WaitPidFlag::WNOHANG;
        loop {
            match waitid(Id::Pid(nix::unistd::Pid::from_raw(pid)), flags) {
                Ok(WaitStatus::StillAlive) => tokio::time::sleep(std::time::Duration::from_millis(10)).await,
                Ok(_) => return Ok(()),
                Err(nix::errno::Errno::EINTR) => {}
                Err(errno) => return Err(errno.into()),
            }
        }
    }
    child.wait().await.map(drop)
}

/// The next line of `reader`, or `None` at its end. Cancel safe: a line cut off by another branch of a `select!`
/// stays in `buf` and the next call completes it.
async fn next_line<R: AsyncBufRead + Unpin>(
    reader: &mut Option<R>,
    buf: &mut Vec<u8>,
) -> std::io::Result<Option<String>> {
    let Some(reader) = reader else { return Ok(None) };
    reader.read_until(b'\n', buf).await?;
    if buf.is_empty() {
        return Ok(None);
    }
    if buf.ends_with(b"\n") {
        buf.pop();
        if buf.ends_with(b"\r") {
            buf.pop();
        }
    }
    let line = String::from_utf8_lossy(buf).into_owned();
    buf.clear();
    Ok(Some(line))
}
