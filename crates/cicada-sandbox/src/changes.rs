//! The runner's git: each call in a cleared environment and a process group of its own, for the checkout and for the
//! step that gives back a run's changes as one patch (ADR 0105).
//!
//! Each git gets the runner's `PATH`, no global or system config, no hooks and a new folder as `HOME`, which holds
//! only the runner's own config file, so it reads no config of the image's, the user's or the agent's: the checkout
//! writes the files as they are stored, and the step reads them as they are. Only a clone of the mount gets that file
//! as its global config: it trusts that one repository whoever owns it. A git's process group is killed once it has
//! ended, past the step's 60 seconds, and when its future is dropped, as on a stop.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::time::Instant;

use crate::{ChangesEnd, PatchState};

/// The most time of the step of the changes, out of the run's time limit.
pub(crate) const STEP_TIME: Duration = Duration::from_secs(60);

/// The most bytes of an error the step records, and of a git error in a message.
pub(crate) const MAX_ERROR_BYTES: usize = 1024;

/// The most bytes of git's stderr the runner keeps before it cuts the error.
const KEPT_STDERR: usize = 4 * 1024;

/// The patch's name, in the step's folder and in `<out>/changes/`.
pub(crate) const PATCH_FILE: &str = "changes.patch";

/// The folder of the changes in `<out>`.
pub(crate) const CHANGES_FOLDER: &str = "changes";

/// The runner's git for one repository on a mount, with a `HOME` of its own that holds only the config of its clones.
pub(crate) struct Git {
    home: tempfile::TempDir,
    mount: PathBuf,
    /// The config that trusts `mount`, in `home`.
    trust: PathBuf,
    path: Option<OsString>,
}

/// Where a git's stdout goes.
enum Stdout<'a> {
    /// Into memory, at most this many bytes.
    Memory(usize),
    /// Into this file, at most this many bytes; one more is the patch over its limit.
    File(&'a Path, u64),
}

/// What a git that ended well wrote on stdout.
struct Ran {
    stdout: Vec<u8>,
    /// The stdout was over its limit: git was killed, and its exit is not read.
    over: bool,
}

impl Git {
    /// A git for the repository at `mount`, which may belong to another user, with a fresh `HOME` under the temporary
    /// folder and the runner's own `PATH`.
    pub(crate) fn new(mount: &Path) -> io::Result<Git> {
        let home = tempfile::Builder::new().prefix("cicada-sandbox-home-").tempdir()?;
        let trust = home.path().join("trust.gitconfig");
        fs::write(&trust, trust_config(mount))?;
        Ok(Git { home, mount: mount.to_owned(), trust, path: std::env::var_os("PATH") })
    }

    /// The command `git -c core.hooksPath=/dev/null <args>` with the cleared environment and `vars`, in a process
    /// group of its own.
    fn command(&self, args: &[&OsStr], vars: &[(&str, &OsStr)]) -> tokio::process::Command {
        let mut command = tokio::process::Command::new("git");
        command
            .env_clear()
            .env("HOME", self.home.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0");
        if let Some(path) = &self.path {
            command.env("PATH", path);
        }
        command
            .envs(vars.iter().copied())
            .arg("-c")
            .arg("core.hooksPath=/dev/null")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .process_group(0);
        command
    }

    /// Runs git with `args`; `Err` with its stderr on one line, cut at 1 KiB, when it fails.
    pub(crate) async fn run(&self, args: &[&OsStr]) -> Result<(), String> {
        self.call(args, &[], Stdout::Memory(0)).await.map(|_| ())
    }

    /// Clones the mount's repository into `to` with `options`. Git trusts it for this clone alone, by a global config
    /// file in the private `HOME`: a clone reads the repository in a child process, which gets no config of the command
    /// line's.
    pub(crate) async fn clone(&self, options: &[&str], to: &Path) -> Result<(), String> {
        let mut args: Vec<&OsStr> = vec!["clone".as_ref(), "--quiet".as_ref()];
        args.extend(options.iter().map(OsStr::new));
        args.extend([OsStr::new("--"), self.mount.as_os_str(), to.as_os_str()]);
        self.call(&args, &[("GIT_CONFIG_GLOBAL", self.trust.as_os_str())], Stdout::Memory(0)).await.map(|_| ())
    }

    /// Runs git with `args` and gives its stdout without the line end.
    pub(crate) async fn output(&self, args: &[&OsStr]) -> Result<String, String> {
        let ran = self.call(args, &[], Stdout::Memory(KEPT_STDERR)).await?;
        Ok(String::from_utf8_lossy(&ran.stdout).trim().to_owned())
    }

    /// Runs one git to its end and kills its process group then, or when this future is dropped.
    async fn call(&self, args: &[&OsStr], vars: &[(&str, &OsStr)], stdout: Stdout<'_>) -> Result<Ran, String> {
        let mut child = self.command(args, vars).spawn().map_err(|error| format!("cannot run git: {error}"))?;
        let group = Group(child.id().and_then(|id| i32::try_from(id).ok()).map(nix::unistd::Pid::from_raw));
        let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else {
            return Err("git has no stdout or stderr".into());
        };
        let read_out = async {
            let read = read_stdout(out, stdout).await;
            if matches!(read, Ok(Ran { over: true, .. })) {
                group.kill();
            }
            read
        };
        let wait = async {
            let status = child.wait().await;
            // The process group outlives no git: whatever it started ends with it.
            group.kill();
            status
        };
        let (read, stderr, status) = tokio::join!(read_out, read_start(err, KEPT_STDERR), wait);
        let ran = read.map_err(|error| format!("cannot read git's output: {error}"))?;
        if ran.over {
            return Ok(ran);
        }
        let status = status.map_err(|error| format!("cannot wait for git: {error}"))?;
        if status.success() {
            return Ok(ran);
        }
        let stderr = stderr.unwrap_or_default();
        let text = String::from_utf8_lossy(&stderr).split_whitespace().collect::<Vec<_>>().join(" ");
        Err(if text.is_empty() { format!("git ended with {status}") } else { text })
    }
}

/// A git's process group, killed when dropped.
struct Group(Option<nix::unistd::Pid>);

impl Group {
    /// Sends SIGKILL to every process of the group. A process group's id is not reused while the group has a member,
    /// so the kill reaches only that group, also after git is reaped.
    fn kill(&self) {
        if let Some(id) = self.0 {
            let _ = nix::sys::signal::killpg(id, nix::sys::signal::Signal::SIGKILL);
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Reads git's stdout into memory or a file, and stops one byte past its limit.
async fn read_stdout(mut out: impl AsyncRead + Unpin, to: Stdout<'_>) -> io::Result<Ran> {
    match to {
        Stdout::Memory(most) => {
            let stdout = read_start(out, most).await?;
            Ok(Ran { stdout, over: false })
        }
        Stdout::File(path, most) => {
            let mut file = File::create_new(path)?;
            let mut written: u64 = 0;
            let mut buffer = vec![0; 64 * 1024];
            loop {
                let read = out.read(&mut buffer).await?;
                if read == 0 {
                    return Ok(Ran { stdout: Vec::new(), over: false });
                }
                written += read as u64;
                if written > most {
                    return Ok(Ran { stdout: Vec::new(), over: true });
                }
                file.write_all(&buffer[..read])?;
            }
        }
    }
}

/// Reads `input` to its end and keeps its first `most` bytes.
async fn read_start(mut input: impl AsyncRead + Unpin, most: usize) -> io::Result<Vec<u8>> {
    let mut kept = Vec::new();
    let mut buffer = vec![0; 8 * 1024];
    loop {
        let read = input.read(&mut buffer).await?;
        if read == 0 {
            return Ok(kept);
        }
        let room = most.saturating_sub(kept.len());
        kept.extend_from_slice(&buffer[..read.min(room)]);
    }
}

/// `text` cut at 1 KiB, on a character.
pub(crate) fn cut(text: &str) -> String {
    let at = text.floor_char_boundary(MAX_ERROR_BYTES);
    text[..at].to_owned()
}

/// What the step found: its record, and the patch in the step's folder when it wrote one.
pub(crate) struct Collected {
    pub(crate) end: ChangesEnd,
    /// The step's folder, with the patch, kept until the patch is moved into `<out>`.
    pub(crate) patch: Option<(tempfile::TempDir, PathBuf)>,
}

/// The step of the changes: one binary patch of `work` against `base`, the full id of the checked-out commit, built
/// in a bare clone of `mirror` that shares its objects, in a fresh folder outside `work`, with an index of its own; at
/// most `max_bytes`. It ends within [`STEP_TIME`], its git killed past it. Any failure is an `error` with no patch.
pub(crate) async fn collect(mirror: &Path, base: &str, work: &Path, max_bytes: u64) -> Collected {
    let deadline = Instant::now() + STEP_TIME;
    match tokio::time::timeout_at(deadline, build(mirror, base, work, max_bytes)).await {
        Ok(Ok((patch, folder))) => {
            let (state, patch) = match patch {
                Some(path) => (PatchState::Written, Some((folder, path))),
                None => (PatchState::None, None),
            };
            Collected { end: ChangesEnd::new(base, state), patch }
        }
        Ok(Err(Built::TooLarge)) => Collected { end: ChangesEnd::new(base, PatchState::TooLarge), patch: None },
        Ok(Err(Built::Failed(why))) => Collected { end: failed(base, &why), patch: None },
        Err(_) => {
            let why = format!("the step of the changes did not end within {} seconds", STEP_TIME.as_secs());
            Collected { end: failed(base, &why), patch: None }
        }
    }
}

/// The record of a failed step.
pub(crate) fn failed(base: &str, why: &str) -> ChangesEnd {
    ChangesEnd { error: Some(cut(why)), ..ChangesEnd::new(base, PatchState::None) }
}

/// Why the step wrote no patch, other than an empty one.
enum Built {
    TooLarge,
    Failed(String),
}

/// The step's work: the path of a patch that is not empty, if any, and the step's folder.
async fn build(
    mirror: &Path,
    base: &str,
    work: &Path,
    max_bytes: u64,
) -> Result<(Option<PathBuf>, tempfile::TempDir), Built> {
    let io = |what: &'static str| move |error: io::Error| Built::Failed(format!("cannot {what}: {error}"));
    let folder = tempfile::Builder::new().prefix("cicada-sandbox-changes-").tempdir().map_err(io("create a folder"))?;
    let git = Git::new(mirror).map_err(io("prepare git's home"))?;
    let repository = folder.path().join("repository.git");
    let index = folder.path().join("index");
    let patch = folder.path().join(PATCH_FILE);
    git.clone(&["--bare", "--shared"], &repository).await.map_err(|why| Built::Failed(format!("git clone: {why}")))?;
    let vars: [(&str, &OsStr); 3] = [
        ("GIT_DIR", repository.as_os_str()),
        ("GIT_WORK_TREE", work.as_os_str()),
        ("GIT_INDEX_FILE", index.as_os_str()),
    ];
    let step = |args: &'static [&'static str]| {
        let mut all: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        all.push(OsStr::new(base));
        all
    };
    let read_tree = step(&["read-tree"]);
    git.call(&read_tree, &vars, Stdout::Memory(0))
        .await
        .map_err(|why| Built::Failed(format!("git read-tree: {why}")))?;
    let add: [&OsStr; 2] = ["add".as_ref(), "-A".as_ref()];
    git.call(&add, &vars, Stdout::Memory(0)).await.map_err(|why| Built::Failed(format!("git add: {why}")))?;
    let mut diff = step(&["diff", "--cached", "--binary", "--no-ext-diff", "--no-textconv", "--no-color"]);
    diff.push(OsStr::new("--"));
    let ran = git
        .call(&diff, &vars, Stdout::File(&patch, max_bytes))
        .await
        .map_err(|why| Built::Failed(format!("git diff: {why}")))?;
    if ran.over {
        return Err(Built::TooLarge);
    }
    let size = fs::metadata(&patch).map_err(io("read the patch"))?.len();
    Ok(((size > 0).then_some(patch), folder))
}

/// A git config that trusts the repository at `path` and nothing else: the path itself, as a bare repository is named,
/// and its `.git`, as one with a work tree is.
fn trust_config(path: &Path) -> Vec<u8> {
    let mut config = b"[safe]\n".to_vec();
    for path in [path, &path.join(".git")] {
        config.extend_from_slice(b"\tdirectory = \"");
        for &byte in path.as_os_str().as_bytes() {
            match byte {
                b'\n' => config.extend_from_slice(b"\\n"),
                b'"' | b'\\' => config.extend_from_slice(&[b'\\', byte]),
                _ => config.push(byte),
            }
        }
        config.extend_from_slice(b"\"\n");
    }
    config
}

/// Removes `<out>/changes` without following a link: a folder with what is in it, or a file or a link of that name.
pub(crate) fn clear(output: &Path) -> io::Result<()> {
    let path = output.join(CHANGES_FOLDER);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path),
        Ok(_) => fs::remove_file(&path),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Moves the patch at `patch` into a new `<out>/changes/`, after [`clear`].
pub(crate) fn move_in(patch: &Path, output: &Path) -> io::Result<()> {
    let folder = output.join(CHANGES_FOLDER);
    fs::create_dir(&folder)?;
    let target = folder.join(PATCH_FILE);
    match fs::rename(patch, &target) {
        Ok(()) => Ok(()),
        // Another file system, as `/out` may be.
        Err(error) if error.kind() == ErrorKind::CrossesDevices => {
            let mut from = File::open(patch)?;
            let mut to = File::create_new(&target)?;
            io::copy(&mut from, &mut to)?;
            to.sync_all()
        }
        Err(error) => Err(error),
    }
}
