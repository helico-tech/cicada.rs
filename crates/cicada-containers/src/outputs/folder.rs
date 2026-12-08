//! [`FolderOutputStore`]: an [`OutputStore`] on files in a folder, one folder per container.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, ErrorKind, Seek, SeekFrom, Write};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    LogEnd, OutputError, OutputErrorKind, OutputStore, StoredFile, StoredLine, check_container_name, clean_output_path,
};
use crate::{CopyFile, LogCursor, LogLine, LogPage};

/// The folder under the root that holds one folder per container.
const CONTAINERS: &str = "containers";
const LOGS: &str = "logs.ndjson";
const FILES: &str = "files.json";
const BLOBS: &str = "blobs";
const TMP: &str = "tmp";
/// How many characters of the container name a folder name keeps, and how many hex digits of its hash follow.
const NAME_PREFIX: usize = 64;
const NAME_HASH: usize = 16;

/// The process-wide locks of every store value: one per container folder, picked by a hash of its path.
static LOCKS: [Mutex<()>; 64] = [const { Mutex::new(()) }; 64];
/// Makes the names of temp files unique within the process.
static TEMP_FILES: AtomicU64 = AtomicU64::new(0);

/// An [`OutputStore`] on files under a folder, the root, for production: one folder per container, written whole and
/// synced to disk before a call returns. It passes `check_output_store`. Clones and other values on the same root
/// share their outputs.
///
/// **Layout on disk.** Stable: later versions keep reading it. A container's folder is
/// [`folder`](Self::folder)`(name)`, `<root>/containers/<safe name>`, where the safe name is the container name's first
/// 64 characters in lower case, `-` and the first 16 hex digits of the SHA-256 of the whole name, such as
/// `job-ad617a0fdd57e3f4` for `Job`; so `Job` and `job` stay apart on a case-insensitive file system. It holds:
///
/// ```text
/// logs.ndjson      one line per append: {"next":"<cursor>","lines":[<LogLine>, ...]}
/// files.json       {"<cleaned path>":{"size":<u64>,"mode":<u32>,"sha256":"<64 hex>"}, ...}
/// blobs/<sha256>   the contents of the files, once per distinct contents
/// tmp/             temp files before their rename
/// ```
///
/// The cursor and lines take their serde forms; reads ignore unknown fields and stop at the first line of the log that
/// is not a whole record, which the next append cuts off. Files and `files.json` are written to `tmp/` and renamed into
/// place. A replaced file's old blob stays until the container's folder goes. The folder is the store's:
/// [`remove`](OutputStore::remove) and [`expire`](Self::expire) delete it whole.
///
/// **One process writes a root.** The store guards its writes with locks that every value in the process shares, not
/// with locks between processes. So one process writes a root: one node, or every writer of the root pinned to the node
/// that has it (the container actors of the job types that use it, and the log archiver). A root on a mount shared by
/// several nodes is not supported: there the promise of [`OutputStore`] that the guard of `append_logs` holds also on
/// other nodes does not apply. Other processes may read a root, as every write is whole when seen.
///
/// The values of one process guard each other's writes only when their roots are the same path once made absolute:
/// [`std::path::absolute`] resolves no link, and on Unix no `..`. A `..`, a link, or another letter case on a
/// case-insensitive file system gives separate locks, so give every value of a root the same path.
///
/// **Errors.** A failed file operation is [`Unavailable`](OutputErrorKind::Unavailable), as a disk or a mount can come
/// back; a `files.json` that is not JSON or names a bad hash, and a missing blob, are
/// [`Other`](OutputErrorKind::Other). Messages name the container, never a path on the host.
///
/// Each call reads the container's whole log file: fine up to tens of megabytes per log.
///
/// ```
/// use cicada_containers::{CopyFile, FolderOutputStore, OutputStore, check_output_store};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let root = tempfile::tempdir()?;
/// let store = FolderOutputStore::new(root.path());
/// store.put_file("Job", &CopyFile::new("/out/report.txt", "done")).await?;
/// assert!(store.folder("Job")?.ends_with("containers/job-ad617a0fdd57e3f4"));
/// assert_eq!(store.read_file("Job", "/out/report.txt").await?.unwrap().contents, b"done");
///
/// check_output_store(&store).await; // the rules of the trait hold
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug)]
pub struct FolderOutputStore {
    root: PathBuf,
    retention: Option<NonZeroU32>,
}

impl FolderOutputStore {
    /// A store on the folder `root`, made absolute; without a retention. It touches no disk: the first write makes the
    /// folders, and reads of a missing root give nothing stored.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let root = std::path::absolute(&root).unwrap_or(root);
        Self { root, retention: None }
    }

    /// The store with a retention of `days`, for [`expire`](Self::expire).
    pub fn with_retention_days(self, days: NonZeroU32) -> Self {
        Self { retention: Some(days), ..self }
    }

    /// The folder of `container`, `<root>/containers/<safe name>`, whether it exists or not;
    /// [`OutputErrorKind::Invalid`] for a name outside [`check_container_name`].
    pub fn folder(&self, container: &str) -> Result<PathBuf, OutputError> {
        Ok(self.root.join(CONTAINERS).join(safe_name(check_container_name(container)?)))
    }

    /// Removes the container folders whose last write, the newest change of their `logs.ndjson` or `files.json`, or
    /// else of the folder itself, is at least the retention's days old, and gives how many it removed. Without a
    /// retention, or without `<root>/containers`, it gives 0. It touches only real folders, no links, whose names the
    /// store makes; anything else stays. It tries every folder, then fails with the first error.
    ///
    /// It is for outputs the container actor's `output_retention` never removes: those of an actor that was deleted
    /// or is gone. Call it from an `App::task` in the process that writes the root, such as hourly. A running
    /// container whose log and files stay quiet for the retention's days loses its stored outputs, so choose days
    /// longer than the longest quiet run.
    pub async fn expire(&self) -> Result<u64, OutputError> {
        let Some(days) = self.retention else { return Ok(0) };
        let containers = self.root.join(CONTAINERS);
        let max_age = Duration::from_secs(u64::from(days.get()) * 24 * 60 * 60);
        joined(tokio::task::spawn_blocking(move || expire_in(&containers, max_age)).await, "expire")
    }

    /// Runs `call` with the container's folder and name on a blocking thread, holding the folder's lock.
    async fn run<T: Send + 'static>(
        &self,
        container: &str,
        call: impl FnOnce(&Path, &str) -> Result<T, OutputError> + Send + 'static,
    ) -> Result<T, OutputError> {
        let folder = self.folder(container)?;
        let name = container.to_owned();
        let result = tokio::task::spawn_blocking(move || {
            let _guard = lock(&folder);
            call(&folder, &name)
        })
        .await;
        joined(result, &format!("outputs of {container}"))
    }
}

#[async_trait]
impl OutputStore for FolderOutputStore {
    async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError> {
        self.run(container, |folder, name| Ok(read_log(folder, name)?.end())).await
    }

    async fn append_logs(
        &self,
        container: &str,
        after: Option<&LogCursor>,
        page: &LogPage,
    ) -> Result<u64, OutputError> {
        let after = after.copied();
        let page = page.clone();
        self.run(container, move |folder, name| append(folder, name, after, &page)).await
    }

    async fn read_logs(&self, container: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
        self.run(container, move |folder, name| {
            let log = read_log(folder, name)?;
            Ok((log.records.into_iter().flat_map(|record| record.lines).enumerate())
                .skip(usize::try_from(from).unwrap_or(usize::MAX))
                .take(limit as usize)
                .map(|(number, line)| StoredLine::new(number as u64, line))
                .collect())
        })
        .await
    }

    async fn put_file(&self, container: &str, file: &CopyFile) -> Result<(), OutputError> {
        check_container_name(container)?;
        let path = clean_output_path(&file.path)?;
        let file = file.clone();
        self.run(container, move |folder, name| put(folder, name, path, &file)).await
    }

    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        self.run(container, |folder, name| {
            let index = read_index(folder, name)?;
            Ok(index.into_iter().map(|(path, entry)| StoredFile::new(path, entry.size, entry.mode)).collect())
        })
        .await
    }

    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        check_container_name(container)?;
        let path = clean_output_path(path)?;
        self.run(container, move |folder, name| {
            let Some(entry) = read_index(folder, name)?.remove(&path) else { return Ok(None) };
            let contents = match fs::read(folder.join(BLOBS).join(&entry.sha256)) {
                Ok(contents) => contents,
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    return Err(damaged(name, format!("the contents of {path} are missing")));
                }
                Err(error) => return Err(unavailable(name, &format!("reading {path}"), &error)),
            };
            Ok(Some(CopyFile { path, contents, mode: entry.mode }))
        })
        .await
    }

    async fn remove(&self, container: &str) -> Result<(), OutputError> {
        self.run(container, |folder, name| remove_folder(folder).map_err(|e| unavailable(name, "removing", &e))).await
    }
}

/// One append in `logs.ndjson`.
#[derive(Deserialize)]
struct Record {
    next: LogCursor,
    lines: Vec<LogLine>,
}

/// One append as it is written.
#[derive(Serialize)]
struct RecordOut<'a> {
    next: &'a LogCursor,
    lines: &'a [LogLine],
}

/// The whole records of a log, and the byte length they take.
struct Log {
    records: Vec<Record>,
    length: u64,
}

impl Log {
    fn end(&self) -> LogEnd {
        LogEnd::new(self.records.last().map(|r| r.next), self.records.iter().map(|r| r.lines.len() as u64).sum())
    }
}

/// An entry of `files.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    size: u64,
    mode: u32,
    sha256: String,
}

/// The container's log up to the first line that is not a whole record: a crash cut it off.
fn read_log(folder: &Path, name: &str) -> Result<Log, OutputError> {
    let bytes = match fs::read(folder.join(LOGS)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(unavailable(name, "reading the log", &error)),
    };
    let mut records = Vec::new();
    let mut length = 0;
    while let Some(line) = bytes[length..].iter().position(|byte| *byte == b'\n') {
        let Ok(record) = serde_json::from_slice::<Record>(&bytes[length..length + line]) else { break };
        records.push(record);
        length += line + 1;
    }
    Ok(Log { records, length: length as u64 })
}

/// The guarded append: cuts a cut-off record, writes the page as one line and syncs it.
fn append(folder: &Path, name: &str, after: Option<LogCursor>, page: &LogPage) -> Result<u64, OutputError> {
    let log = read_log(folder, name)?;
    let end = log.end();
    if end.cursor != after {
        let show = |cursor: Option<LogCursor>| cursor.map_or_else(|| "none".to_owned(), |c| c.to_string());
        return Err(OutputError::new(
            OutputErrorKind::Conflict,
            format!("logs of {name}: the stored cursor is {}, not {}", show(end.cursor), show(after)),
        ));
    }
    let mut record = serde_json::to_vec(&RecordOut { next: &page.next, lines: &page.lines })
        .map_err(|e| OutputError::new(OutputErrorKind::Other, format!("logs of {name}: {e}")))?;
    record.push(b'\n');
    let io = |error: io::Error| unavailable(name, "appending to the log", &error);
    make_dirs(folder).map_err(io)?;
    let path = folder.join(LOGS);
    let new = !path.try_exists().map_err(io)?;
    let mut file = OpenOptions::new().write(true).create(true).truncate(false).open(&path).map_err(io)?;
    if file.metadata().map_err(io)?.len() != log.length {
        file.set_len(log.length).map_err(io)?;
    }
    file.seek(SeekFrom::Start(log.length)).map_err(io)?;
    file.write_all(&record).map_err(io)?;
    file.sync_data().map_err(io)?;
    if new {
        sync_dir(folder).map_err(io)?;
    }
    Ok(end.lines + page.lines.len() as u64)
}

/// The container's `files.json`, empty when missing, or `Other` when it is damaged.
fn read_index(folder: &Path, name: &str) -> Result<BTreeMap<String, Entry>, OutputError> {
    let bytes = match fs::read(folder.join(FILES)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(unavailable(name, "reading the file index", &error)),
    };
    let index: BTreeMap<String, Entry> =
        serde_json::from_slice(&bytes).map_err(|e| damaged(name, format!("the file index is not JSON: {e}")))?;
    for (path, entry) in &index {
        let hex = entry.sha256.len() == 64 && entry.sha256.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if !hex {
            return Err(damaged(name, format!("the file index names the hash {:?} for {path}", entry.sha256)));
        }
    }
    Ok(index)
}

/// Stores `file` at the cleaned `path`: its blob when missing, then `files.json`; nothing for an equal entry.
fn put(folder: &Path, name: &str, path: String, file: &CopyFile) -> Result<(), OutputError> {
    let mut index = read_index(folder, name)?;
    let entry = Entry { size: file.contents.len() as u64, mode: file.mode, sha256: hex(&file.contents) };
    if index.get(&path) == Some(&entry) {
        return Ok(());
    }
    let io = |error: io::Error| unavailable(name, &format!("writing {path}"), &error);
    let blob = folder.join(BLOBS).join(&entry.sha256);
    if !blob.try_exists().map_err(io)? {
        write_whole(folder, &blob, &file.contents).map_err(io)?;
    }
    index.insert(path.clone(), entry);
    let bytes = serde_json::to_vec(&index).map_err(|e| OutputError::new(OutputErrorKind::Other, e.to_string()))?;
    write_whole(folder, &folder.join(FILES), &bytes).map_err(io)
}

/// Writes `contents` to a temp file in the container's `tmp/`, syncs it and renames it to `target`, then syncs the
/// target's folder.
fn write_whole(folder: &Path, target: &Path, contents: &[u8]) -> io::Result<()> {
    let target_folder = target.parent().expect("a target in a folder");
    let temp_folder = folder.join(TMP);
    make_dirs(target_folder)?;
    make_dirs(&temp_folder)?;
    let target_name = target.file_name().expect("a named target").to_string_lossy();
    let count = TEMP_FILES.fetch_add(1, Ordering::Relaxed);
    let temp = temp_folder.join(format!("{target_name}.{}.{count}", std::process::id()));
    let written = (|| {
        let mut file = File::create(&temp)?;
        file.write_all(contents)?;
        file.sync_all()?;
        fs::rename(&temp, target)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp); // best effort: the error that counts is the write's
    }
    written?;
    sync_dir(target_folder)
}

/// Makes `path` with its missing parents, and syncs the parent of each folder it makes.
fn make_dirs(path: &Path) -> io::Result<()> {
    let mut missing = Vec::new();
    let mut next = Some(path);
    while let Some(dir) = next.filter(|dir| !dir.as_os_str().is_empty()) {
        match fs::metadata(dir) {
            Ok(_) => break,
            Err(error) if error.kind() == ErrorKind::NotFound => missing.push(dir),
            Err(error) => return Err(error),
        }
        next = dir.parent();
    }
    for dir in missing.into_iter().rev() {
        match fs::create_dir(dir) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
        if let Some(parent) = dir.parent().filter(|parent| !parent.as_os_str().is_empty()) {
            sync_dir(parent)?;
        }
    }
    Ok(())
}

/// Syncs a folder's entries to disk; only Unix can.
#[cfg(unix)]
fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> io::Result<()> {
    Ok(())
}

/// Deletes a container's folder whole; `Ok` when it is missing.
fn remove_folder(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Removes the old container folders in `containers`: see [`FolderOutputStore::expire`].
fn expire_in(containers: &Path, max_age: Duration) -> Result<u64, OutputError> {
    let failed = |what: String, error: io::Error| {
        OutputError::new(OutputErrorKind::Unavailable, format!("expire: {what}: {error}"))
    };
    let entries = match fs::read_dir(containers) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(failed("listing the container folders".to_owned(), error)),
    };
    let mut removed = 0;
    let mut first_error = None;
    for entry in entries {
        let expired = (|| {
            let entry = entry.map_err(|e| failed("listing the container folders".to_owned(), e))?;
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str().filter(|name| is_safe_name(name)) else { return Ok(false) };
            let what = || format!("the container folder {name}");
            // `file_type` does not follow a link.
            if !entry.file_type().map_err(|e| failed(what(), e))?.is_dir() {
                return Ok(false);
            }
            let folder = containers.join(name);
            if !is_old(&folder, max_age).map_err(|e| failed(what(), e))? {
                return Ok(false);
            }
            let _guard = lock(&folder);
            if !is_old(&folder, max_age).map_err(|e| failed(what(), e))? {
                return Ok(false);
            }
            remove_folder(&folder).map_err(|e| failed(what(), e))?;
            Ok(true)
        })();
        match expired {
            Ok(true) => removed += 1,
            Ok(false) => {}
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    first_error.map_or(Ok(removed), Err)
}

/// Whether the folder's last write, the newest change of its log and file index or else of the folder, is at least
/// `max_age` ago; false for a folder that is gone.
fn is_old(folder: &Path, max_age: Duration) -> io::Result<bool> {
    let modified = |path: &Path| match fs::metadata(path) {
        Ok(metadata) => metadata.modified().map(Some),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    };
    let files = [modified(&folder.join(LOGS))?, modified(&folder.join(FILES))?];
    let Some(last) = files.into_iter().flatten().max().map_or_else(|| modified(folder), |last| Ok(Some(last)))? else {
        return Ok(false);
    };
    Ok(SystemTime::now().duration_since(last).is_ok_and(|age| age >= max_age))
}

/// The folder name of a valid container name: its first 64 characters in lower case, `-`, and 16 hex digits of the
/// SHA-256 of the whole name.
fn safe_name(container: &str) -> String {
    let mut name: String = container.chars().take(NAME_PREFIX).collect::<String>().to_ascii_lowercase();
    name.push('-');
    name.push_str(&hex(container.as_bytes())[..NAME_HASH]);
    name
}

/// Whether `name` is one [`safe_name`] can make: `[a-z0-9][a-z0-9_.-]{0,63}-[0-9a-f]{16}`.
fn is_safe_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    let Some(split) = bytes.len().checked_sub(NAME_HASH + 1) else { return false };
    let (prefix, suffix) = bytes.split_at(split);
    (1..=NAME_PREFIX).contains(&prefix.len())
        && matches!(prefix[0], b'a'..=b'z' | b'0'..=b'9')
        && prefix.iter().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-'))
        && suffix[0] == b'-'
        && suffix[1..].iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The SHA-256 of `bytes` in lower-case hex.
fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The lock of a container folder, shared by every store value in the process.
fn lock(folder: &Path) -> MutexGuard<'static, ()> {
    let mut hasher = DefaultHasher::new();
    folder.hash(&mut hasher);
    // A panic under the lock leaves whole files only: every write is renamed or synced into place.
    LOCKS[(hasher.finish() % LOCKS.len() as u64) as usize].lock().unwrap_or_else(PoisonError::into_inner)
}

/// The result of a blocking call; its panic goes on in the caller.
fn joined<T>(result: Result<Result<T, OutputError>, tokio::task::JoinError>, what: &str) -> Result<T, OutputError> {
    match result {
        Ok(result) => result,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(error) => Err(OutputError::new(OutputErrorKind::Unavailable, format!("{what}: {error}"))),
    }
}

fn unavailable(name: &str, what: &str, error: &io::Error) -> OutputError {
    OutputError::new(OutputErrorKind::Unavailable, format!("outputs of {name}: {what}: {error}"))
}

fn damaged(name: &str, what: String) -> OutputError {
    OutputError::new(OutputErrorKind::Other, format!("outputs of {name} are damaged: {what}"))
}

#[cfg(test)]
mod tests;
