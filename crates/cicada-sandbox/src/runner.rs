//! `cicada-sandbox run`: one run of an agent program inside its container (ADR 0097), on Unix.
//!
//! [`run`] reads `<in>/run.json` ([`RunFile`]); checks that `<out>` is a writable folder, creates `<work>`, compiles
//! the output schema and checks out the commit, resolved to its full id, with git in a cleared environment that reads
//! no config of the image's (`badInput` when any of it fails, the file asks for changes without a checkout, or its
//! door's URL is not `http://<host>:<port>`, before the program starts); for Claude Code writes a config folder of the
//! run's own, with `mcp.json`, which registers this binary's `mcp` as the server `cicada` ([`crate::mcp`]:
//! `submit_result`, `report_progress`, `add_artifact`), and with a door also the server `door`, the door's `/mcp` over
//! HTTP with the run token as bearer, and sets `ANTHROPIC_BASE_URL` to the door and `ANTHROPIC_API_KEY` to the run
//! token and removes `ANTHROPIC_AUTH_TOKEN` and `CLAUDE_CODE_OAUTH_TOKEN`, so no key of the image's is used, and points
//! each model name of Claude Code (`ANTHROPIC_DEFAULT_<name>_MODEL`) at a model of the run file, as the door lets only
//! those through; with a door, whatever the harness, points the program's `HTTPS_PROXY`, `HTTP_PROXY` and their
//! lowercase names at the door's proxy with the run token and sets `NO_PROXY` and `no_proxy` to one list, the image's
//! own entries of both, the loopback names and the door's host, and waits for its `GET /ready` to answer `204`, asking
//! every 500 ms with each try at most 2 seconds, and ends `runnerFailed` when it has not within 5 minutes; runs the
//! harness with each event as one JSON line of at most 15 KiB on stdout and every stored event whole in
//! `<out>/transcript.jsonl`; kills what the program left; when the file asks for changes and the program ended by
//! itself, gives them back as one patch in `<out>/changes/` (ADR 0105) and kills what that step left; removes a partial
//! result that `submit_result` did not finish; keeps Claude Code's session in `<out>/session/`; without
//! `keepThoughts` leaves the thoughts out of the events and the session; checks `<out>/result.json` against the
//! schema; and writes `<out>/end.json` ([`RunnerEnd`]) last. On SIGTERM it stops the program and ends as `stopped`.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::time::Duration;

use jsonschema::Validator;
use serde_json::{Value, json};
use tokio::signal::unix::{SignalKind, signal};

use crate::changes::{self, Git, cut};
use crate::ready::READY_LIMIT;
use crate::{
    AgentEvent, ChangesEnd, ClaudeCode, Command, DeltaOf, DoorAccess, Draft, EventBody, EventSink, Harness,
    HarnessError, HarnessSpec, Outcome, RunContext, RunFile, RunnerEnd, Sequence, Stream,
};

/// The most bytes of one stdout line, its line end included: Docker splits a log line at 16 KiB.
pub const LINE_CAP: usize = 15 * 1024;

/// The name of the door's MCP server in Claude Code's config.
const DOOR_SERVER: &str = "door";

/// How long the program and what it started get after SIGTERM before SIGKILL, when the runner is process 1.
const STOP_GRACE: Duration = Duration::from_secs(3);

/// The folders of a run, `/in`, `/out` and `/work` in its container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    /// Where `run.json`, `instructions/*.md` and `skills/<name>/` are; read only.
    pub input: PathBuf,
    /// Where the transcript, the session, the result and `end.json` go.
    pub output: PathBuf,
    /// Where the program runs, with the checkout when there is one.
    pub work: PathBuf,
}

/// Runs the run of `folders` to its end and writes `end.json`; the runner's exit code is the returned outcome's
/// [`Outcome::exit_code`]. A panic ends it as `runnerFailed`.
///
/// The harness kills the program's process group once the program has exited, and returns once the program's stdout
/// and stderr are closed. When the runner is process 1 of its container, it then kills every other process, before it
/// copies the session and checks the result, so nothing changes `<out>` after the check; on SIGTERM it sends every
/// other process SIGTERM and, 3 seconds later, SIGKILL. Otherwise a SIGTERM drops the program's run, which kills its
/// group at once. A process that left the group (`setsid`) and holds the program's stdout or stderr keeps the run
/// open, as process 1 too, until it closes them or the run is stopped, as the program itself could.
///
/// **The changes** (ADR 0105). When the run file asks for them and the program ended by itself, the runner builds one
/// binary patch of `<work>` against the checked-out commit, untracked files included and ignored ones left out, in a
/// bare clone of the checkout's mirror in a fresh folder, with an index of its own. It runs nothing the agent's
/// repository configures and uses none of its index. Each git it runs has an empty `HOME`, the runner's `PATH`, no
/// global or system config and no hooks, runs in a process group of its own, killed when that git ends, and the step
/// has 60 seconds. As process 1 the runner then kills every other process again. It clears `<out>/changes/` without
/// following a link and moves a patch that is neither empty nor over `maxBytes` in as `changes.patch`; the step's
/// record is `end.json`'s `changes` ([`crate::ChangesEnd`]). A stopped run gives back none, and its `<out>/changes/`
/// is removed.
///
/// **The MCP server.** For Claude Code, `mcp.json` registers [`std::env::current_exe`] with the argument `mcp` as the
/// server `cicada`: a host that calls `run` from a binary of its own makes that binary the server, so it must answer
/// `mcp` as `cicada-sandbox mcp` does ([`crate::mcp::Server`]). With a door it also registers the server `door`:
/// `{"type": "http", "url": "<door>/mcp", "headers": {"Authorization": "Bearer <token>"}}`, the door's MCP endpoint,
/// which lists the run's tools of remote MCP servers, none when it has none; Claude Code names them
/// `mcp__door__<server>__<tool>`.
///
/// **Thoughts** (ADR 0150). With `keepThoughts: false` a thought of Claude Code, whole or a delta, is dropped before
/// the events are numbered, so nothing in them says that it was there. So is a line of its output that starts as an
/// object and is not JSON, as one that was cut off can hold a thought. The copy of the session loses its thinking
/// blocks, redacted ones too, and each line that held nothing else; a line that named such a line names the one before
/// it, so Claude Code can go on from the copy.
pub async fn run(folders: Folders) -> RunnerEnd {
    let output = folders.output.clone();
    let end = match tokio::spawn(execute(folders)).await {
        Ok(end) => end,
        Err(error) => RunnerEnd::new(Outcome::RunnerFailed).message(format!("the runner failed: {error}")),
    };
    match write_end(&output, &end) {
        Ok(()) => end,
        Err(error) => {
            eprintln!("cicada-sandbox: cannot write end.json: {error}");
            if let Some(message) = &end.message {
                eprintln!("cicada-sandbox: {message}");
            }
            // The output folder that is not usable is itself the bad input; any other failure is the runner's.
            if end.outcome == Outcome::BadInput { end } else { RunnerEnd { outcome: Outcome::RunnerFailed, ..end } }
        }
    }
}

/// Why a run ended before its program started, or the runner's own failure.
enum Failure {
    BadInput(String),
    Runner(String),
}

impl Failure {
    fn end(self) -> RunnerEnd {
        match self {
            Failure::BadInput(message) => RunnerEnd::new(Outcome::BadInput).message(message),
            Failure::Runner(message) => RunnerEnd::new(Outcome::RunnerFailed).message(message),
        }
    }
}

/// What the run needs once it is prepared.
struct Setup {
    harness: Box<dyn Harness>,
    ctx: RunContext,
    schema: Option<Validator>,
    /// Claude Code's config folder, removed when the run ends.
    config: Option<tempfile::TempDir>,
    /// Whether the session keeps its thoughts.
    keep_thoughts: bool,
    /// The changes the run file asks for.
    changes: Option<Asked>,
}

/// The changes a run asks for: a patch of at most `max_bytes` against `base`, the full id the checkout resolved,
/// built from a clone of `mirror`.
struct Asked {
    mirror: PathBuf,
    base: String,
    max_bytes: u64,
}

async fn execute(folders: Folders) -> RunnerEnd {
    let mut terms = match signal(SignalKind::terminate()) {
        Ok(terms) => terms,
        Err(error) => return Failure::Runner(format!("cannot handle SIGTERM: {error}")).end(),
    };
    let transcript = match open_transcript(&folders.output) {
        Ok(transcript) => transcript,
        Err(error) => {
            let message = format!("the output folder {} is not a writable folder: {error}", folders.output.display());
            return Failure::BadInput(message).end();
        }
    };
    let mut sink = RunnerSink::new(transcript);
    let prepared = tokio::select! {
        prepared = prepare(&folders, &mut sink, READY_LIMIT) => Some(prepared),
        _ = terms.recv() => None,
    };
    let setup = match prepared {
        Some(Ok(setup)) => setup,
        Some(Err(failure)) => return RunnerEnd { last_seq: sink.last_stored, ..failure.end() },
        None => {
            let end = RunnerEnd::new(Outcome::Stopped).message("stopped by SIGTERM before the program started");
            return RunnerEnd { last_seq: sink.last_stored, ..end };
        }
    };

    let process_one = std::process::id() == 1;
    let (result, mut stopped) = {
        let mut running = pin!(setup.harness.run(&setup.ctx, &mut sink));
        tokio::select! {
            result = &mut running => (Some(result), false),
            _ = terms.recv() => {
                if process_one {
                    signal_every_other_process(nix::sys::signal::Signal::SIGTERM);
                    let result = match tokio::time::timeout(STOP_GRACE, &mut running).await {
                        Ok(result) => result,
                        Err(_) => {
                            signal_every_other_process(nix::sys::signal::Signal::SIGKILL);
                            running.await
                        }
                    };
                    (Some(result), true)
                } else {
                    // Dropping the run kills the program's process group.
                    (None, true)
                }
            }
        }
    };
    if process_one {
        kill_and_reap_every_other_process().await;
    }
    let mut record = None;
    if let Some(asked) = &setup.changes {
        let mut collected = None;
        if !stopped {
            let step = changes::collect(&asked.mirror, &asked.base, &folders.work, asked.max_bytes);
            // A stop drops the step, which kills its git.
            collected = tokio::select! {
                collected = step => Some(collected),
                _ = terms.recv() => None,
            };
            stopped = collected.is_none();
            // Nothing that ran during the step outlives it.
            if process_one {
                kill_and_reap_every_other_process().await;
            }
        }
        record = collected.map(|collected| give_back(collected, &asked.base, &folders.output));
        // A stopped run gives back no changes, and nothing the agent left there looks like them.
        if record.is_none()
            && let Err(error) = changes::clear(&folders.output)
        {
            eprintln!("cicada-sandbox: cannot remove the changes folder: {error}");
        }
    }

    let mut end = RunnerEnd::new(Outcome::Completed);
    end.changes = record;
    let mut failure = None;
    // A result `submit_result` did not finish is not the result.
    let left = crate::mcp::remove_partial_result(&folders.output);
    match result {
        Some(Ok(harness_end)) => {
            end.exit_code = harness_end.exit_code;
            end.reason = harness_end.reason;
            end.session = harness_end.session;
            end.model = harness_end.model;
            end.usage = harness_end.usage;
        }
        Some(Err(HarnessError::Sink(error))) => {
            failure = Some((Outcome::RunnerFailed, format!("cannot write an event: {error}")));
        }
        Some(Err(error)) => failure = Some((Outcome::ProgramFailed, error.to_string())),
        None => {}
    }
    if let Err(error) = left
        && !matches!(failure, Some((Outcome::RunnerFailed, _)))
    {
        failure = Some((Outcome::RunnerFailed, format!("cannot remove a partial result: {error}")));
    }
    if let Some(config) = &setup.config {
        match copy_sessions(config.path(), &folders.output, setup.keep_thoughts) {
            Ok(sessions) => {
                if let ([session], None) = (sessions.as_slice(), &end.session) {
                    end.session = Some(session.clone());
                }
            }
            // The runner's own failure wins over the program's.
            Err(error) if !matches!(failure, Some((Outcome::RunnerFailed, _))) => {
                failure = Some((Outcome::RunnerFailed, format!("cannot keep the session: {error}")));
            }
            Err(_) => {}
        }
    }
    end.last_seq = sink.last_stored;

    let (outcome, message) = if stopped {
        (Outcome::Stopped, Some("stopped by SIGTERM".to_owned()))
    } else if let Some((outcome, message)) = failure {
        (outcome, Some(message))
    } else if end.exit_code != Some(0) {
        let message = match end.exit_code {
            Some(code) => format!("the program exited with code {code}"),
            None => "a signal ended the program".to_owned(),
        };
        (Outcome::ProgramFailed, Some(message))
    } else if let Some(reason) = end.reason.as_deref().filter(|reason| *reason != "success") {
        (Outcome::ProgramFailed, Some(format!("the program ended with {reason}")))
    } else if let Some(schema) = &setup.schema {
        match check_result(schema, &folders.output.join("result.json")) {
            Ok(()) => (Outcome::Completed, None),
            Err(message) => (Outcome::InvalidOutput, Some(message)),
        }
    } else {
        (Outcome::Completed, None)
    };
    RunnerEnd { outcome, message, ..end }
}

/// Writes what the step found into `<out>/changes/`, after removing what is there without following a link, and gives
/// its record: an `error` with no patch when the folder cannot be cleared or the patch cannot be moved in.
fn give_back(collected: changes::Collected, base: &str, output: &Path) -> ChangesEnd {
    if let Err(error) = changes::clear(output) {
        return changes::failed(base, &format!("cannot remove the changes folder: {error}"));
    }
    let Some((_folder, patch)) = collected.patch else {
        return collected.end;
    };
    match changes::move_in(&patch, output) {
        Ok(()) => collected.end,
        Err(error) => {
            let _ = changes::clear(output);
            changes::failed(base, &format!("cannot write the patch: {error}"))
        }
    }
}

/// Checks the output folder by creating `transcript.jsonl` in it, empty.
fn open_transcript(output: &Path) -> io::Result<File> {
    if !fs::metadata(output)?.is_dir() {
        return Err(io::Error::new(ErrorKind::NotADirectory, "not a folder"));
    }
    OpenOptions::new().write(true).create(true).truncate(true).open(output.join("transcript.jsonl"))
}

/// Everything before the program: the work folder, the run's file, the schema, the instructions, the checkout,
/// Claude Code's config, and the wait for the door, at most `ready_limit`.
async fn prepare(folders: &Folders, sink: &mut RunnerSink, ready_limit: Duration) -> Result<Setup, Failure> {
    fs::create_dir_all(&folders.work).map_err(|error| {
        Failure::BadInput(format!("cannot create the work folder {}: {error}", folders.work.display()))
    })?;
    let path = folders.input.join("run.json");
    let text = fs::read_to_string(&path)
        .map_err(|error| Failure::BadInput(format!("cannot read {}: {error}", path.display())))?;
    let file = RunFile::parse(&text).map_err(Failure::BadInput)?;
    if file.changes.is_some() && file.checkout.is_none() {
        return Err(Failure::BadInput("run.json asks for changes and has no checkout".into()));
    }
    let door = match &file.door {
        Some(door) => Some((door.authority().map_err(Failure::BadInput)?, door)),
        None => None,
    };
    let schema = match &file.output_schema {
        Some(schema) => Some(
            crate::schema::validator(schema)
                .map_err(|why| Failure::BadInput(format!("the output schema does not compile: {why}")))?,
        ),
        None => None,
    };
    let instructions = read_instructions(&folders.input.join("instructions")).map_err(Failure::BadInput)?;
    let mut changes = None;
    if let Some(checkout) = &file.checkout {
        let base = check_out(&checkout.from, &checkout.commit, &folders.work, sink).await?;
        changes = file.changes.map(|asked| Asked { mirror: checkout.from.clone(), base, max_bytes: asked.max_bytes });
    }
    let keep_thoughts = file.keep_thoughts;
    let mut ctx = RunContext::new(&folders.work, file.prompt.as_str());
    if let Some((authority, door)) = &door {
        for (name, value) in proxy_env(authority, &door.token, |name| std::env::var(name).ok()) {
            ctx = ctx.env(name, value);
        }
    }
    let setup = match &file.harness {
        HarnessSpec::Command { argv } => {
            let harness = Box::new(Command::new(argv.iter().cloned()));
            Setup { harness, ctx, schema, config: None, keep_thoughts, changes }
        }
        HarnessSpec::ClaudeCode { model, max_turns, effort, models } => {
            sink.keep_thoughts = keep_thoughts;
            let config = claude_config(&instructions, folders, schema.is_some(), door.as_ref().map(|(_, door)| *door))
                .map_err(|error| Failure::Runner(format!("cannot write Claude Code's config: {error}")))?;
            let mcp_config = config.path().join("mcp.json");
            let mut harness = ClaudeCode::new()
                .arg("--setting-sources")
                .arg("user")
                .arg("--permission-mode")
                .arg("bypassPermissions")
                .arg("--mcp-config")
                .arg(mcp_config.to_string_lossy())
                .arg("--strict-mcp-config");
            harness.model = model.clone();
            harness.max_turns = *max_turns;
            harness.effort = *effort;
            let mut ctx = ctx.env("CLAUDE_CONFIG_DIR", config.path().to_string_lossy());
            if let Some((_, door)) = &door {
                // The door's key only: no key of the image's or the runner's environment reaches Claude Code.
                ctx = ctx
                    .env("ANTHROPIC_BASE_URL", &door.url)
                    .env("ANTHROPIC_API_KEY", &door.token)
                    .env_remove("ANTHROPIC_AUTH_TOKEN")
                    .env_remove("CLAUDE_CODE_OAUTH_TOKEN");
                if let Some(model) = model {
                    for (name, model) in model_names(model, models) {
                        ctx = ctx.env(name, model);
                    }
                }
            }
            Setup { harness: Box::new(harness), ctx, schema, config: Some(config), keep_thoughts, changes }
        }
    };
    if let Some((authority, _)) = door
        && !crate::ready::wait_ready(authority, ready_limit).await
    {
        return Err(door_not_ready(ready_limit, &mut io::stderr()));
    }
    Ok(setup)
}

/// Where each model name of Claude Code points in a run of `model` whose door lets `models` through too: at the first
/// of them whose ID has the name, else at `model`. Claude Code's own choice is the newest model of each name, which the
/// run did not name.
fn model_names<'a>(model: &'a str, models: &'a [String]) -> [(&'static str, &'a str); 4] {
    [
        ("ANTHROPIC_DEFAULT_OPUS_MODEL", "opus"),
        ("ANTHROPIC_DEFAULT_SONNET_MODEL", "sonnet"),
        ("ANTHROPIC_DEFAULT_HAIKU_MODEL", "haiku"),
        ("ANTHROPIC_DEFAULT_FABLE_MODEL", "fable"),
    ]
    .map(|(variable, name)| {
        let mut named = std::iter::once(model).chain(models.iter().map(String::as_str));
        (variable, named.find(|id| id.contains(name)).unwrap_or(model))
    })
}

/// The proxy variables of the agent's program in a run whose door is at `authority` (`<host>:<port>`) with the run
/// token `token`: `HTTPS_PROXY`, `https_proxy`, `HTTP_PROXY` and `http_proxy` set to the door's proxy with the token as
/// the password, and `NO_PROXY` and `no_proxy` both set to one list: the entries of the image's own `NO_PROXY` and
/// `no_proxy`, which `image` gives, in that order, without empty ones or repeats; then `localhost`, `127.0.0.1` and
/// `::1`, which never leave the container, so the agent's own local servers stay direct; then the door's host, so
/// that calls to the door itself, Claude Code's to `ANTHROPIC_BASE_URL`, go to it straight in origin form and never
/// through a proxy, which the door refuses. One list for both names, as clients read one or the other first.
fn proxy_env(authority: &str, token: &str, image: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
    let mut url = url::Url::parse(&format!("http://{authority}")).expect("a checked authority parses");
    // Percent-encoded where it must be; `run` is any user name, which the door does not read.
    let _ = url.set_username("run");
    let _ = url.set_password(Some(token));
    let proxy = url.as_str().strip_suffix('/').unwrap_or(url.as_str()).to_owned();
    let host = authority.rsplit_once(':').map_or(authority, |(host, _)| host);
    let own: Vec<String> = ["NO_PROXY", "no_proxy"].iter().filter_map(|name| image(name)).collect();
    let mut direct: Vec<&str> = Vec::new();
    let entries = own.iter().flat_map(|list| list.split(',')).map(str::trim);
    for entry in entries.chain(["localhost", "127.0.0.1", "::1", host]) {
        if !entry.is_empty() && !direct.contains(&entry) {
            direct.push(entry);
        }
    }
    let direct = direct.join(",");
    let mut vars: Vec<(&'static str, String)> =
        ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"].map(|name| (name, proxy.clone())).into();
    vars.extend(["NO_PROXY", "no_proxy"].map(|name| (name, direct.clone())));
    vars
}

/// The runner's failure when its door did not answer `GET /ready` within `limit`, with the cause written to `stderr`.
fn door_not_ready(limit: Duration, stderr: &mut dyn Write) -> Failure {
    let within = match limit.as_secs() {
        seconds if seconds > 0 && seconds % 60 == 0 && limit.subsec_nanos() == 0 => format!("{} minutes", seconds / 60),
        _ => format!("{limit:?}"),
    };
    let message = format!("the door did not answer GET /ready within {within}");
    // Nothing more to do when stderr is gone: `end.json` holds the message too.
    let _ = writeln!(stderr, "cicada-sandbox: {message}");
    Failure::Runner(message)
}

/// The texts of `<in>/instructions/*.md`, in the order of their names; none when the folder is missing.
fn read_instructions(folder: &Path) -> Result<Vec<String>, String> {
    let cannot = |error: io::Error| format!("cannot read the instructions in {}: {error}", folder.display());
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(cannot(error)),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let path = entry.map_err(cannot)?.path();
        if path.extension().is_some_and(|extension| extension == "md") && path.is_file() {
            paths.push(path);
        }
    }
    paths.sort();
    paths.iter().map(|path| fs::read_to_string(path).map_err(cannot)).collect()
}

/// Clones the repository at `from` into `work` and checks out `commit`, detached, and gives its full id; `from` is only
/// read. Git runs as in the step of the changes, without the image's config, so no filter changes a file the step would
/// then see as an edit.
async fn check_out(from: &Path, commit: &str, work: &Path, sink: &mut RunnerSink) -> Result<String, Failure> {
    if commit.is_empty() || commit.starts_with('-') {
        return Err(Failure::BadInput(format!("the commit `{commit}` is not a commit")));
    }
    let text = format!("Checking out {commit} from {}", from.display());
    sink.emit(Draft::new(EventBody::Progress { text, stream: Stream::Out }))
        .map_err(|error| Failure::Runner(error.to_string()))?;
    let git = Git::new(from).map_err(|error| Failure::Runner(format!("cannot prepare git's home: {error}")))?;
    let cannot_clone = |why: String| Failure::BadInput(format!("cannot clone {}: {}", from.display(), cut(&why)));
    git.clone(&["--no-hardlinks"], work).await.map_err(cannot_clone)?;
    let cannot_check_out = |why: String| Failure::BadInput(format!("cannot check out {commit}: {}", cut(&why)));
    // The full id, before the program: the step's clone of the mirror has its branches, so a short id or a branch with
    // a hex name could name another commit there.
    let commit_of = format!("{commit}^{{commit}}");
    let resolve: [&OsStr; 5] =
        ["-C".as_ref(), work.as_os_str(), "rev-parse".as_ref(), "--verify".as_ref(), commit_of.as_ref()];
    let full = git.output(&resolve).await.map_err(cannot_check_out)?;
    let checkout: [&OsStr; 8] = [
        "-C".as_ref(),
        work.as_os_str(),
        "-c".as_ref(),
        "advice.detachedHead=false".as_ref(),
        "checkout".as_ref(),
        "--quiet".as_ref(),
        "--detach".as_ref(),
        full.as_ref(),
    ];
    git.run(&checkout).await.map_err(cannot_check_out)?;
    Ok(full)
}

/// Claude Code's config folder of the run, fresh under the temporary folder: `settings.json` (nonessential traffic
/// and WebFetch's preflight off, permissions bypassed), `CLAUDE.md` from the
/// instructions with an import of the checkout's `CLAUDE.md` and, with a schema, a last line on `submit_result`;
/// `skills/` from `<in>/skills`; and `mcp.json` with the server `cicada`, this binary's `mcp` with the run's folders,
/// and with a door the server `door`, its `/mcp` with the run token.
fn claude_config(
    instructions: &[String],
    folders: &Folders,
    with_schema: bool,
    door: Option<&DoorAccess>,
) -> io::Result<tempfile::TempDir> {
    let config = tempfile::Builder::new().prefix("cicada-sandbox-claude-").tempdir()?;
    let settings = json!({
        "env": {"CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1"},
        "permissions": {"defaultMode": "bypassPermissions"},
        // WebFetch would first ask api.anthropic.com whether a page's domain may be fetched, which no egress profile
        // may list, and refuse every page without an answer.
        "skipWebFetchPreflight": true,
    });
    fs::write(config.path().join("settings.json"), serde_json::to_string_pretty(&settings)? + "\n")?;
    let mut parts: Vec<String> = instructions.iter().map(|text| text.trim_end().to_owned()).collect();
    let checkout_instructions = folders.work.join("CLAUDE.md");
    if checkout_instructions.is_file() {
        // Claude Code reads the import with the file's own imports; `--setting-sources user` reads nothing else of
        // the checkout.
        parts.push(format!("@{}", checkout_instructions.display()));
    }
    if with_schema {
        parts.push(SUBMIT_RESULT_LINE.to_owned());
    }
    let mut text = parts.join("\n\n");
    if !text.is_empty() {
        text.push('\n');
    }
    fs::write(config.path().join("CLAUDE.md"), text)?;
    let skills = folders.input.join("skills");
    if skills.is_dir() {
        copy_folder(&skills, &config.path().join("skills"))?;
    }
    let folder = |path: &Path| std::path::absolute(path).map(|path| path.to_string_lossy().into_owned());
    let server = json!({
        "type": "stdio",
        "command": std::env::current_exe()?,
        "args": ["mcp", "--in", folder(&folders.input)?, "--out", folder(&folders.output)?, "--work", folder(&folders.work)?],
    });
    let mut mcp = json!({"mcpServers": {crate::mcp::SERVER_NAME: server}});
    if let Some(door) = door {
        // The door's own MCP endpoint, reached straight as `NO_PROXY` names its host; the token is the agent's anyway.
        let authorization = format!("Bearer {}", door.token);
        mcp["mcpServers"][DOOR_SERVER] =
            json!({"type": "http", "url": format!("{}/mcp", door.url), "headers": {"Authorization": authorization}});
    }
    fs::write(config.path().join("mcp.json"), serde_json::to_string_pretty(&mcp)? + "\n")?;
    Ok(config)
}

/// The last line of Claude Code's `CLAUDE.md` in a run with an output schema.
const SUBMIT_RESULT_LINE: &str = "Give your final answer by calling the tool `submit_result` of the MCP server `cicada` \
    with the answer as `result`. It checks the answer against the run's output schema at once: fix what it names and \
    call it again. The last valid answer counts.";

/// Copies the folders and files of `from` into `to`; links and other kinds are left out.
fn copy_folder(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_folder(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Copies Claude Code's session files, `<config>/projects/*/*.jsonl`, to `<out>/session/`, without their thoughts
/// unless `keep_thoughts`, and returns their ids. The config folder is the run's own, so every session in it is the
/// run's.
fn copy_sessions(config: &Path, output: &Path, keep_thoughts: bool) -> io::Result<Vec<String>> {
    let projects = config.join("projects");
    if !projects.is_dir() {
        return Ok(Vec::new());
    }
    let target = output.join("session");
    match fs::symlink_metadata(&target) {
        Ok(meta) if !meta.is_dir() => fs::remove_file(&target)?,
        _ => {}
    }
    let mut sessions = Vec::new();
    for project in fs::read_dir(&projects)? {
        let project = project?;
        if !project.file_type()?.is_dir() {
            continue;
        }
        for file in fs::read_dir(project.path())? {
            let file = file?;
            let path = file.path();
            let Some(session) = path.file_stem().and_then(|stem| stem.to_str()) else { continue };
            if file.file_type()?.is_file() && path.extension().is_some_and(|extension| extension == "jsonl") {
                fs::create_dir_all(&target)?;
                let copy = target.join(file.file_name());
                if keep_thoughts {
                    fs::copy(&path, copy)?;
                } else {
                    let mut to = BufWriter::new(File::create(copy)?);
                    session_without_thoughts(BufReader::new(File::open(&path)?), &mut to)?;
                    to.flush()?;
                }
                sessions.push(session.to_owned());
            }
        }
    }
    sessions.sort();
    Ok(sessions)
}

/// Writes the lines of the session `from` to `to` without their thinking blocks. A line of a message that held nothing
/// else is left out, and each later line that names it, as its parent or otherwise, names its parent instead; what a
/// compaction preserved names only lines that are left ([`relink_compaction`]). A line that is not JSON is left out
/// too: a line that was cut off can hold a thought.
fn session_without_thoughts(from: impl BufRead, to: &mut impl Write) -> io::Result<()> {
    // The parent of each line that is left out, by its id.
    let mut parents: HashMap<String, Value> = HashMap::new();
    for line in from.split(b'\n') {
        let Ok(Value::Object(mut line)) = serde_json::from_slice(&line?) else { continue };
        for (name, value) in &mut line {
            if name != "uuid"
                && let Some(parent) = value.as_str().and_then(|id| parents.get(id))
            {
                *value = parent.clone();
            }
        }
        if let Some(compaction) = line.get_mut("compactMetadata") {
            relink_compaction(compaction, |id| id.as_str().is_some_and(|id| parents.contains_key(id)));
        }
        let empty = |line: &serde_json::Map<String, Value>| {
            line.get("message").and_then(|message| message.get("content")).is_some_and(|content| *content == json!([]))
        };
        let was_empty = empty(&line);
        line.values_mut().for_each(drop_thoughts);
        if !was_empty && empty(&line) {
            if let Some(id) = line.get("uuid").and_then(Value::as_str) {
                parents.insert(id.to_owned(), line.get("parentUuid").cloned().unwrap_or(Value::Null));
            }
            continue;
        }
        serde_json::to_writer(&mut *to, &line)?;
        to.write_all(b"\n")?;
    }
    Ok(())
}

/// Takes the lines that are `gone` out of what a compaction preserved, a part of the session that Claude Code goes on
/// with after its summary: out of its lists, and as its first or last line, which the first or last line that is left
/// becomes.
fn relink_compaction(compaction: &mut Value, gone: impl Fn(&Value) -> bool) {
    for list in ["uuids", "allUuids"] {
        if let Some(ids) = compaction.pointer_mut(&format!("/preservedMessages/{list}")).and_then(Value::as_array_mut) {
            ids.retain(|id| !gone(id));
        }
    }
    let left = compaction.pointer("/preservedMessages/uuids").and_then(Value::as_array);
    let ends = left.and_then(|ids| Some([("headUuid", ids.first()?.clone()), ("tailUuid", ids.last()?.clone())]));
    for (end, id) in ends.into_iter().flatten() {
        if let Some(line) = compaction.pointer_mut(&format!("/preservedSegment/{end}")).filter(|line| gone(line)) {
            *line = id;
        }
    }
}

/// Removes every thinking block, redacted or not, from the lists in `value`.
fn drop_thoughts(value: &mut Value) {
    match value {
        Value::Array(items) => {
            items.retain(|item| !matches!(item["type"].as_str(), Some("thinking" | "redacted_thinking")));
            items.iter_mut().for_each(drop_thoughts);
        }
        Value::Object(fields) => fields.values_mut().for_each(drop_thoughts),
        _ => {}
    }
}

/// Checks `<out>/result.json` against the schema; `Err` with why it is missing, not JSON, or the first place that
/// does not match.
fn check_result(schema: &Validator, path: &Path) -> Result<(), String> {
    let name = "result.json";
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(format!("{name} is not a file")),
        Err(error) if error.kind() == ErrorKind::NotFound => return Err(format!("{name} is missing")),
        Err(error) => return Err(format!("cannot read {name}: {error}")),
    }
    let text = fs::read(path).map_err(|error| format!("cannot read {name}: {error}"))?;
    let value: Value = serde_json::from_slice(&text).map_err(|error| format!("{name} is not JSON: {error}"))?;
    match crate::schema::problems(schema, &value, 1) {
        Ok(problems) => match problems.first() {
            None => Ok(()),
            Some(problem) => Err(format!("{name} does not match the output schema {problem}")),
        },
        Err(why) => Err(format!("{why} of {name}")),
    }
}

/// Writes `<out>/end.json`, over anything there: a file, a link or a folder of that name is removed first.
fn write_end(output: &Path, end: &RunnerEnd) -> io::Result<()> {
    let path = output.join("end.json");
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path)?,
        Ok(_) => fs::remove_file(&path)?,
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut file = OpenOptions::new().write(true).create_new(true).open(&path)?;
    file.write_all(&(serde_json::to_vec(end)?))?;
    file.write_all(b"\n")?;
    file.sync_all()
}

/// Sends `signal` to every process the runner may signal but itself: as process 1, every other process of its
/// container. Only called when the runner is process 1.
fn signal_every_other_process(signal: nix::sys::signal::Signal) {
    let _ = nix::sys::signal::kill(nix::unistd::Pid::from_raw(-1), signal);
}

/// Kills every other process of the container and reaps them all, so none can change `<out>` after the program.
async fn kill_and_reap_every_other_process() {
    signal_every_other_process(nix::sys::signal::Signal::SIGKILL);
    let _ = tokio::task::spawn_blocking(|| {
        // Until no child is left (`ECHILD`).
        while let Ok(_) | Err(nix::errno::Errno::EINTR) = nix::sys::wait::waitpid(None::<nix::unistd::Pid>, None) {}
    })
    .await;
}

/// The runner's sink: each event as one line on stdout, cut to [`LINE_CAP`], and each stored one whole in the
/// transcript first.
struct RunnerSink {
    sequence: Sequence,
    transcript: File,
    /// The `seq` of the last event in the transcript.
    last_stored: Option<u64>,
    /// The message of each call of `report_progress` without its result yet, by tool use id.
    progress: HashMap<String, String>,
    /// Whether the program's thoughts are events.
    keep_thoughts: bool,
}

impl EventSink for RunnerSink {
    /// Writes the event; after a result without an error of a call of `report_progress`, a `progress` of `out` with
    /// the call's message, its item and the result's parent. Without `keep_thoughts` it leaves out what is or can hold
    /// a thought, before the event gets its number.
    fn emit(&mut self, draft: Draft) -> Result<(), HarnessError> {
        if !self.keep_thoughts && can_hold_a_thought(&draft.body) {
            return Ok(());
        }
        let progress = self.progress_after(&draft);
        self.write(draft)?;
        match progress {
            Some(progress) => self.write(progress),
            None => Ok(()),
        }
    }
}

/// Whether an event of Claude Code is a thought or can hold one: a thought, a delta of one, or a line of its output
/// that starts as an object and is not JSON, as one that was cut off.
fn can_hold_a_thought(body: &EventBody) -> bool {
    match body {
        EventBody::Thought { .. } | EventBody::Delta { of: DeltaOf::Thought, .. } => true,
        EventBody::Progress { text, stream: Stream::Out } => text.trim_start().starts_with('{'),
        _ => false,
    }
}

impl RunnerSink {
    fn new(transcript: File) -> Self {
        let progress = HashMap::new();
        RunnerSink { sequence: Sequence::new(), transcript, last_stored: None, progress, keep_thoughts: true }
    }

    /// The `progress` that follows `draft`: the message of a call of `report_progress` once its result came without
    /// an error. The call's message is kept until its result.
    fn progress_after(&mut self, draft: &Draft) -> Option<Draft> {
        let item = draft.item.as_ref()?;
        match &draft.body {
            EventBody::ToolCall { name, input } if name == crate::mcp::PROGRESS_TOOL => {
                let message = input.get("message").and_then(Value::as_str)?;
                self.progress.insert(item.clone(), message.to_owned());
                None
            }
            EventBody::ToolResult { is_error, .. } => {
                let text = self.progress.remove(item)?;
                let progress = Draft::new(EventBody::Progress { text, stream: Stream::Out });
                (!is_error).then(|| progress.item(item.clone()).parent(draft.parent.clone()))
            }
            _ => None,
        }
    }

    fn write(&mut self, draft: Draft) -> Result<(), HarnessError> {
        let fail = |error: io::Error| HarnessError::Sink(Box::new(error));
        let event = self.sequence.stamp(draft);
        if event.body.is_stored() {
            let mut whole = serde_json::to_vec(&event).map_err(|error| fail(error.into()))?;
            whole.push(b'\n');
            self.transcript.write_all(&whole).map_err(fail)?;
            self.last_stored = Some(event.seq);
        }
        let mut line = stdout_line(&event).map_err(|error| fail(error.into()))?;
        line.push('\n');
        let mut stdout = io::stdout().lock();
        stdout.write_all(line.as_bytes()).and_then(|()| stdout.flush()).map_err(fail)
    }
}

/// The stdout line of `event`, without its line end: whole when it fits [`LINE_CAP`] with the line end, else with
/// `cut` and its long field cut at a character boundary; `input` and `output` then hold the start of their JSON text.
/// A kind without a long field is written whole.
pub(crate) fn stdout_line(event: &AgentEvent) -> serde_json::Result<String> {
    let line = serde_json::to_string(event)?;
    if line.len() < LINE_CAP {
        return Ok(line);
    }
    let mut cut = event.clone();
    cut.cut = true;
    if let EventBody::ToolCall { input: value, .. } | EventBody::ToolResult { output: value, .. } = &mut cut.body {
        *value = Value::String(value.to_string());
    }
    loop {
        let line = serde_json::to_string(&cut)?;
        let over = (line.len() + 1).saturating_sub(LINE_CAP);
        let Some(text) = long_field(&mut cut.body).filter(|text| over > 0 && !text.is_empty()) else {
            return Ok(line);
        };
        // Each byte of the field is at least one byte of the line, so the cut takes at least `over` off the line.
        let keep = text.floor_char_boundary(text.len().saturating_sub(over));
        text.truncate(keep);
    }
}

/// The field of `body` that a cut shortens.
fn long_field(body: &mut EventBody) -> Option<&mut String> {
    match body {
        EventBody::Message { text, .. }
        | EventBody::Thought { text }
        | EventBody::Progress { text, .. }
        | EventBody::Delta { text, .. } => Some(text),
        EventBody::ToolCall { input: Value::String(text), .. }
        | EventBody::ToolResult { output: Value::String(text), .. } => Some(text),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Role;

    /// The value both no-proxy names get with the image's `NO_PROXY` and `no_proxy`.
    fn direct(upper: Option<&str>, lower: Option<&str>) -> String {
        let image = |name: &str| match name {
            "NO_PROXY" => upper.map(str::to_owned),
            "no_proxy" => lower.map(str::to_owned),
            _ => None,
        };
        let vars = proxy_env("door:8080", "t", image);
        let (upper, lower) = (&vars[4], &vars[5]);
        assert_eq!((upper.0, lower.0), ("NO_PROXY", "no_proxy"));
        assert_eq!(upper.1, lower.1, "one list for both names");
        upper.1.clone()
    }

    #[test]
    fn both_names_get_the_merged_list_with_loopback_and_the_door() {
        assert_eq!(direct(None, None), "localhost,127.0.0.1,::1,door");
        assert_eq!(direct(Some("localhost,.internal"), None), "localhost,.internal,127.0.0.1,::1,door");
        assert_eq!(direct(None, Some(".corp, ,10.0.0.0/8")), ".corp,10.0.0.0/8,localhost,127.0.0.1,::1,door");
        assert_eq!(direct(Some("a,,b"), Some("b, a,c,door")), "a,b,c,door,localhost,127.0.0.1,::1");
    }

    fn event(body: EventBody) -> AgentEvent {
        Sequence::new().stamp(Draft::new(body).item("toolu_01"))
    }

    fn line_of(event: &AgentEvent) -> (String, AgentEvent) {
        let line = stdout_line(event).unwrap();
        assert!(line.len() < LINE_CAP, "{} bytes", line.len());
        let back: AgentEvent = serde_json::from_str(&line).unwrap();
        assert_eq!((back.seq, &back.item), (event.seq, &event.item));
        (line, back)
    }

    #[test]
    fn a_small_event_is_written_whole_without_a_cut_mark() {
        let event = event(EventBody::Message { role: Role::Assistant, text: "Done.".into() });
        let (line, back) = line_of(&event);
        assert_eq!(back, event);
        assert!(!line.contains("cut"), "{line}");
    }

    #[test]
    fn a_long_text_is_cut_at_a_character_boundary() {
        let text = "é".repeat(20_000) + "end";
        for body in [
            EventBody::Message { role: Role::User, text: text.clone() },
            EventBody::Thought { text: text.clone() },
            EventBody::Progress { text: text.clone(), stream: Stream::Err },
            EventBody::Delta { text: text.clone(), of: DeltaOf::Message },
        ] {
            let (line, back) = line_of(&event(body));
            assert!(line.contains(r#""cut":true"#), "{line}");
            assert!(back.cut);
            let (EventBody::Message { text: cut, .. }
            | EventBody::Thought { text: cut }
            | EventBody::Progress { text: cut, .. }
            | EventBody::Delta { text: cut, .. }) = &back.body
            else {
                panic!("{:?}", back.body)
            };
            assert!(text.starts_with(cut.as_str()));
            assert!(cut.len() > LINE_CAP - 1024, "{} bytes kept", cut.len());
        }
    }

    #[test]
    fn a_large_tool_result_becomes_the_start_of_its_json_text() {
        let output = json!([{"type": "text", "text": "\"quoted\"\n".repeat(12_000)}]);
        let (_, back) = line_of(&event(EventBody::ToolResult { output: output.clone(), is_error: false }));
        let EventBody::ToolResult { output: Value::String(start), .. } = &back.body else { panic!("{:?}", back.body) };
        assert!(output.to_string().starts_with(start.as_str()));
        assert!(back.cut);
        let input = json!({"content": "x".repeat(100_000)});
        let (_, back) = line_of(&event(EventBody::ToolCall { name: "Write".into(), input: input.clone() }));
        let EventBody::ToolCall { input: Value::String(start), name } = &back.body else { panic!("{:?}", back.body) };
        assert_eq!(name, "Write");
        assert!(input.to_string().starts_with(start.as_str()));
    }

    /// Scenario: A door that never answers. With a short limit, `prepare` gives the runner's failure, which ends the
    /// run `runnerFailed` with exit code 6 and the cause; the cause goes to stderr first.
    #[tokio::test]
    async fn a_door_that_never_answers_fails_the_runner_at_the_limit() {
        let root = tempfile::tempdir().unwrap();
        let folders =
            Folders { input: root.path().join("in"), output: root.path().join("out"), work: root.path().join("work") };
        fs::create_dir_all(&folders.input).unwrap();
        // A port that was free a moment ago: each connect is refused.
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let file = RunFile::new(HarnessSpec::Command { argv: vec!["true".into()] }, "")
            .door(format!("http://{free}"), "run-token");
        fs::write(folders.input.join("run.json"), serde_json::to_string(&file).unwrap()).unwrap();
        let mut sink = RunnerSink::new(tempfile::tempfile().unwrap());
        let started = std::time::Instant::now();
        let Err(failure) = prepare(&folders, &mut sink, Duration::from_millis(600)).await else {
            panic!("the program would start")
        };
        assert!(started.elapsed() >= Duration::from_millis(600), "{:?}", started.elapsed());
        let end = failure.end();
        assert_eq!((end.outcome, end.outcome.exit_code()), (Outcome::RunnerFailed, 6));
        assert_eq!(end.message.as_deref(), Some("the door did not answer GET /ready within 600ms"));

        let mut stderr = Vec::new();
        let end = door_not_ready(READY_LIMIT, &mut stderr).end();
        let line = "cicada-sandbox: the door did not answer GET /ready within 5 minutes\n";
        assert_eq!(String::from_utf8(stderr).unwrap(), line);
        assert_eq!((end.outcome.exit_code(), end.message.as_deref()), (6, Some(&line[16..line.len() - 1])));
    }

    #[test]
    fn a_line_that_fits_with_its_line_end_is_not_cut() {
        let mut text = String::new();
        let mut fits = event(EventBody::Thought { text: text.clone() });
        while serde_json::to_string(&fits).unwrap().len() + 1 < LINE_CAP {
            text.push('a');
            fits = event(EventBody::Thought { text: text.clone() });
        }
        assert_eq!(serde_json::to_string(&fits).unwrap().len() + 1, LINE_CAP);
        assert_eq!(stdout_line(&fits).unwrap(), serde_json::to_string(&fits).unwrap());
        text.push('b');
        let over = event(EventBody::Thought { text });
        let line = stdout_line(&over).unwrap();
        assert!(line.contains(r#""cut":true"#), "{line}");
        assert!(line.len() < LINE_CAP);
    }
}
