//! [`FolderOutputStore`]: an [`OutputStore`] on files in a folder, one folder per container.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom, Write};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use futures::stream;
use serde::{Deserialize, Serialize};

use super::{
    LogEnd, OpenFile, OutputError, OutputErrorKind, OutputStore, StoredFile, StoredLine, check_container_name,
    clean_output_path, hex, is_safe_name, stored_name,
};
use crate::{CopyFile, LogCursor, LogLine, LogPage};

/// The folder under the root that holds one folder per container.
const CONTAINERS: &str = "containers";
const LOGS: &str = "logs.ndjson";
const FILES: &str = "files.json";
const BLOBS: &str = "blobs";
const TMP: &str = "tmp";
/// The first step of a read of the log's last record from its end; each next step is twice as long.
const TAIL_READ: u64 = 64 * 1024;
/// The part of the log in which a read looks for its first line from record to record; it halves a longer log.
const SEARCH_READ: u64 = 64 * 1024;
/// More bytes than a record has before its lines.
const HEAD_READ: u64 = 512;
/// The largest part of a file that `open_file` reads at once.
const FILE_READ: u64 = 64 * 1024;

/// The process-wide locks of every store value: one per container folder, picked by a hash of its path. Reads share it.
static LOCKS: [RwLock<()>; 64] = [const { RwLock::new(()) }; 64];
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
/// logs.ndjson      one line per append: {"next":"<cursor>","stored":{"lines":<u64>,"bytes":<u64>},"cut":true,
///                  "lines":[<LogLine>, ...]}; `stored` counts up to and with it, `cut` only when true
/// files.json       {"<cleaned path>":{"size":<u64>,"mode":<u32>,"sha256":"<64 hex>"}, ...}
/// blobs/<sha256>   the contents of the files, once per distinct contents
/// tmp/             temp files before their rename
/// ```
///
/// The cursor and lines take their serde forms; reads ignore unknown fields and stop at the first line of the log that
/// is not a whole record, which the next append cuts off. A record without `stored`, of an earlier version, is read
/// too. Files and `files.json` are written to `tmp/` and renamed into place. A replaced file's old blob stays until the
/// container's folder goes. The folder is the store's: [`remove`](OutputStore::remove) and [`expire`](Self::expire)
/// delete it whole.
///
/// **One process writes the outputs of a container.** The store guards its writes with locks that every value in the
/// process shares, not with locks between processes. So one process writes for a container: the one that hosts its
/// actor, with the log archiver. Two processes of one machine may share a root when each has container job types of its
/// own. Of these, one calls [`expire`](Self::expire), and spares the containers that run. A root on a mount shared by
/// several nodes that host one type is not supported: there the promise of [`OutputStore`] that the guard of
/// `append_logs` holds also on other nodes does not apply. Other processes may read a root, as every write is whole
/// when seen.
///
/// The values of one process guard each other's writes only when their roots are the same path once made absolute:
/// [`std::path::absolute`] resolves no link, and on Unix no `..`. A `..`, a link, or another letter case on a
/// case-insensitive file system gives separate locks, so give every value of a root the same path.
///
/// **Errors.** A failed file operation is [`Unavailable`](OutputErrorKind::Unavailable), as a disk or a mount can come
/// back; a `files.json` that is not JSON or names a bad hash, and a missing blob, are
/// [`Other`](OutputErrorKind::Other). Messages name the container, never a path on the host.
///
/// [`log_end`](OutputStore::log_end) and [`append_logs`](OutputStore::append_logs) read the last record of the log
/// alone, whatever its length. When a crash cut that record off or an earlier version wrote it, they read the whole
/// log, one record in memory at a time, until the next append. [`read_logs`](OutputStore::read_logs) finds its first
/// line by the `stored` of a few records and reads on from there, so a page costs the same anywhere in the log. A log
/// that starts with records of an earlier version, without `stored`, can be read from its start for each page. The
/// readers of a container do not wait for each other.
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
        Ok(self.root.join(CONTAINERS).join(stored_name(check_container_name(container)?)))
    }

    /// Removes the container folders whose last write, the newest change of their `logs.ndjson` or `files.json`, or
    /// else of the folder itself, is at least the retention's days old, and gives how many it removed. Without a
    /// retention, or without `<root>/containers`, it gives 0. It touches only real folders, no links, whose names the
    /// store makes; anything else stays. It tries every folder, then fails with the first error.
    ///
    /// It is for outputs the container actor's `output_retention` never removes: those of an actor that was deleted
    /// or is gone. Call it from an `App::task` in the process that writes the root, such as hourly. A running
    /// container whose log and files stay quiet for the retention's days loses its stored outputs, so choose days
    /// longer than the longest quiet run, or spare it with [`expire_except`](Self::expire_except).
    ///
    /// Drop the future to stop it, such as when the node stops: the container folder it is at goes whole, and the rest
    /// stays for the next call.
    pub async fn expire(&self) -> Result<u64, OutputError> {
        self.expire_except(|_| false).await
    }

    /// As [`expire`](Self::expire), but leaves each container for which `spared` is true, whatever its age: those that
    /// still run, for one. `spared` gets the name that the store keeps the container under, [`stored_name`] of its
    /// name.
    ///
    /// ```
    /// use std::collections::BTreeSet;
    /// use std::num::NonZeroU32;
    ///
    /// use cicada_containers::{FolderOutputStore, stored_name};
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let root = tempfile::tempdir()?;
    /// let store = FolderOutputStore::new(root.path()).with_retention_days(NonZeroU32::new(30).unwrap());
    /// let running = BTreeSet::from(["job-42"].map(stored_name));
    /// store.expire_except(move |name| running.contains(name)).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn expire_except(&self, spared: impl Fn(&str) -> bool + Send + 'static) -> Result<u64, OutputError> {
        let Some(days) = self.retention else { return Ok(0) };
        let containers = self.root.join(CONTAINERS);
        let max_age = Duration::from_secs(u64::from(days.get()) * 24 * 60 * 60);
        // A dropped future does not end its blocking thread, for which a runtime waits at its end.
        let stop = StopOnDrop(Arc::new(AtomicBool::new(false)));
        let stopped = Arc::clone(&stop.0);
        joined(tokio::task::spawn_blocking(move || expire_in(&containers, max_age, &spared, &stopped)).await, "expire")
    }

    /// Runs the write `call` with the container's folder and name on a blocking thread, holding the folder's lock alone.
    async fn write<T: Send + 'static>(
        &self,
        container: &str,
        call: impl FnOnce(&Path, &str) -> Result<T, OutputError> + Send + 'static,
    ) -> Result<T, OutputError> {
        let (folder, name) = (self.folder(container)?, container.to_owned());
        let result = tokio::task::spawn_blocking(move || {
            // A panic under the lock leaves whole files only: every write is renamed or synced into place.
            let _guard = lock(&folder).write().unwrap_or_else(PoisonError::into_inner);
            call(&folder, &name)
        });
        joined(result.await, &format!("outputs of {container}"))
    }

    /// As [`write`](Self::write) for the read `call`, which shares the lock with other reads.
    async fn read<T: Send + 'static>(
        &self,
        container: &str,
        call: impl FnOnce(&Path, &str) -> Result<T, OutputError> + Send + 'static,
    ) -> Result<T, OutputError> {
        let (folder, name) = (self.folder(container)?, container.to_owned());
        let result = tokio::task::spawn_blocking(move || {
            let _guard = lock(&folder).read().unwrap_or_else(PoisonError::into_inner);
            call(&folder, &name)
        });
        joined(result.await, &format!("outputs of {container}"))
    }
}

#[async_trait]
impl OutputStore for FolderOutputStore {
    async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError> {
        self.read(container, |folder, name| Ok(log_tail(folder, name)?.end)).await
    }

    async fn append_logs(
        &self,
        container: &str,
        after: Option<&LogCursor>,
        page: &LogPage,
    ) -> Result<u64, OutputError> {
        let after = after.copied();
        let page = page.clone();
        self.write(container, move |folder, name| append(folder, name, after, &page)).await
    }

    async fn read_logs(&self, container: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
        self.read(container, move |folder, name| {
            let Some(mut log) = open_log(folder, name)? else { return Ok(Vec::new()) };
            read_lines(&mut log, from, limit as usize).map_err(|error| unavailable(name, "reading the log", &error))
        })
        .await
    }

    async fn put_file(&self, container: &str, file: &CopyFile) -> Result<(), OutputError> {
        check_container_name(container)?;
        let path = clean_output_path(&file.path)?;
        let file = file.clone();
        self.write(container, move |folder, name| put(folder, name, path, &file)).await
    }

    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        self.read(container, |folder, name| {
            let index = read_index(folder, name)?;
            Ok(index.into_iter().map(|(path, entry)| StoredFile::new(path, entry.size, entry.mode)).collect())
        })
        .await
    }

    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        check_container_name(container)?;
        let path = clean_output_path(path)?;
        self.read(container, move |folder, name| {
            let Some((mut blob, entry)) = open_blob(folder, name, &path)? else { return Ok(None) };
            let mut contents = Vec::new();
            blob.read_to_end(&mut contents).map_err(|error| unavailable(name, &format!("reading {path}"), &error))?;
            Ok(Some(CopyFile { path, contents, mode: entry.mode }))
        })
        .await
    }

    async fn open_file(&self, container: &str, path: &str) -> Result<Option<OpenFile>, OutputError> {
        check_container_name(container)?;
        let path = clean_output_path(path)?;
        let (name, wanted) = (container.to_owned(), path.clone());
        let opened = self.read(container, move |folder, name| open_blob(folder, name, &wanted)).await?;
        let Some((blob, entry)) = opened else { return Ok(None) };
        // Without the folder's lock: a blob is never written again, and one that is deleted stays readable while open.
        let what = format!("reading {path}");
        let contents = stream::try_unfold((blob, entry.size), move |(blob, left)| {
            let (name, what) = (name.clone(), what.clone());
            async move {
                let read = tokio::task::spawn_blocking(move || {
                    let mut part = Vec::new();
                    (&blob)
                        .take(FILE_READ)
                        .read_to_end(&mut part)
                        .map_err(|error| unavailable(&name, &what, &error))?;
                    if part.is_empty() && left > 0 {
                        return Err(damaged(&name, format!("{what}: the contents end {left} bytes too early")));
                    }
                    let left = left.saturating_sub(part.len() as u64);
                    Ok((!part.is_empty()).then_some((part, (blob, left))))
                });
                joined(read.await, "reading a file")
            }
        });
        Ok(Some(OpenFile::new(path, entry.size, entry.mode, contents)))
    }

    async fn remove(&self, container: &str) -> Result<(), OutputError> {
        self.write(container, |folder, name| remove_folder(folder).map_err(|e| unavailable(name, "removing", &e))).await
    }
}

/// One append in `logs.ndjson`.
#[derive(Deserialize)]
struct Record {
    next: LogCursor,
    /// Absent in a record of a version that did not write it.
    #[serde(default)]
    stored: Option<Stored>,
    #[serde(default)]
    cut: bool,
    lines: Vec<LogLine>,
}

/// One append as it is written.
#[derive(Serialize)]
struct RecordOut<'a> {
    next: &'a LogCursor,
    stored: Stored,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    cut: bool,
    lines: &'a [LogLine],
}

/// What a [`Record`] says before its lines.
#[derive(Deserialize)]
struct RecordHead {
    #[serde(default)]
    stored: Option<Stored>,
}

/// What the log holds up to and with a record.
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
struct Stored {
    lines: u64,
    /// The bytes of the lines' texts.
    bytes: u64,
}

/// The end of a log's whole records, and the byte length they take.
#[derive(Default)]
struct Tail {
    end: LogEnd,
    length: u64,
}

impl Tail {
    /// The end at `record`, the last one, with `stored` up to and with it.
    fn new(record: &Record, stored: Stored, length: u64) -> Self {
        let mut end = LogEnd::new(Some(record.next), stored.lines, stored.bytes);
        end.cut = record.cut;
        Self { end, length }
    }
}

/// An entry of `files.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    size: u64,
    mode: u32,
    sha256: String,
}

/// The container's log file, or `None` when it has none.
fn open_log(folder: &Path, name: &str) -> Result<Option<File>, OutputError> {
    match File::open(folder.join(LOGS)) {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(unavailable(name, "reading the log", &error)),
    }
}

/// Where the container's log ends: from its last record alone, or from all of them when that one is cut off, as by a
/// crash, or does not say what is stored.
fn log_tail(folder: &Path, name: &str) -> Result<Tail, OutputError> {
    let Some(mut file) = open_log(folder, name)? else { return Ok(Tail::default()) };
    let io = |error: io::Error| unavailable(name, "reading the log", &error);
    if let Some(tail) = last_record(&mut file).map_err(io)? {
        return Ok(tail);
    }
    file.seek(SeekFrom::Start(0)).map_err(io)?;
    let (mut tail, mut stored) = (Tail::default(), Stored::default());
    each_line(file, |line, length| {
        let Ok(record) = serde_json::from_slice::<Record>(line) else { return false };
        stored.lines += record.lines.len() as u64;
        stored.bytes += record.lines.iter().map(|line| line.text.len() as u64).sum::<u64>();
        tail = Tail::new(&record, stored, length);
        true
    })
    .map_err(io)?;
    Ok(tail)
}

/// The log's end from its last record, read backwards in steps that double, so it costs a few times that record
/// whatever the length of the log; `None` when that record is not whole or does not say what is stored.
fn last_record(log: &mut (impl Read + Seek)) -> io::Result<Option<Tail>> {
    let length = log.seek(SeekFrom::End(0))?;
    let mut step = TAIL_READ;
    loop {
        let start = length.saturating_sub(step);
        log.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        log.by_ref().take(length - start).read_to_end(&mut bytes)?;
        let Some(b'\n') = bytes.pop() else { return Ok(None) };
        let before = bytes.iter().rposition(|byte| *byte == b'\n');
        if before.is_none() && start > 0 {
            step = step.saturating_mul(2);
            continue;
        }
        let record = serde_json::from_slice::<Record>(&bytes[before.map_or(0, |newline| newline + 1)..]);
        return Ok(record.ok().and_then(|record| Some(Tail::new(&record, record.stored?, length))));
    }
}

/// Gives each whole line of the log, without its newline, and the byte length up to and with it, one in memory at a
/// time, until `each` returns false, as for a line that is no record.
fn each_line(log: impl Read, mut each: impl FnMut(&[u8], u64) -> bool) -> io::Result<()> {
    let mut log = BufReader::new(log);
    let (mut line, mut length) = (Vec::new(), 0);
    loop {
        line.clear();
        length += log.read_until(b'\n', &mut line)? as u64;
        let Some(b'\n') = line.pop() else { return Ok(()) };
        if !each(&line, length) {
            return Ok(());
        }
    }
}

/// Up to `limit` stored lines from line number `from`, to the first line of the log that is not a whole record: a crash
/// cut it off.
fn read_lines(log: &mut (impl Read + Seek), from: u64, limit: usize) -> io::Result<Vec<StoredLine>> {
    let start = if from == 0 { 0 } else { find_record(log, from)? };
    log.seek(SeekFrom::Start(start))?;
    let (mut lines, mut number) = (Vec::new(), 0);
    each_line(log, |line, _| {
        // A record with only lines before `from` needs no parsing. The first one after a `start` is such a record.
        if let Some(stored) = stored_with(line).flatten().filter(|stored| stored.lines <= from) {
            number = stored.lines;
            return true;
        }
        let Ok(record) = serde_json::from_slice::<Record>(line) else { return false };
        for line in record.lines {
            if number >= from && lines.len() < limit {
                lines.push(StoredLine::new(number, line));
            }
            number += 1;
        }
        lines.len() < limit
    })?;
    Ok(lines)
}

/// Where to read the log from to come to the line `from` soon: 0, or the start of a record that says what is stored,
/// with only lines before `from`. It halves the log until a small part is left, and reads the start of one record each
/// time. A record without that count, of an earlier version, can only be counted from the log's start.
fn find_record(log: &mut (impl Read + Seek), from: u64) -> io::Result<u64> {
    let (mut low, mut high) = (0, log.seek(SeekFrom::End(0))?);
    while high - low > SEARCH_READ {
        let middle = low + (high - low) / 2;
        log.seek(SeekFrom::Start(middle))?;
        let mut part = BufReader::new(&mut *log);
        let start = middle + part.skip_until(b'\n')? as u64;
        let mut head = Vec::new();
        if start < high {
            part.take(HEAD_READ).read_to_end(&mut head)?;
        }
        match stored_with(&head) {
            Some(None) => return Ok(0),
            Some(Some(stored)) if stored.lines <= from => low = start,
            // Past the line, or not a whole record, which is only the last one.
            _ => high = middle,
        }
    }
    Ok(low)
}

/// What the record that starts with `line` says is stored, read without its lines, which come last; `Some(None)` for a
/// record that does not say it, and `None` when the start is not that of a record.
fn stored_with(line: &[u8]) -> Option<Option<Stored>> {
    const LINES: &[u8] = br#""lines":["#;
    let line = &line[..line.len().min(HEAD_READ as usize)];
    let mut head = line[..line.windows(LINES.len()).position(|part| part == LINES)?].to_vec();
    if head.last() == Some(&b',') {
        head.pop();
    }
    head.push(b'}');
    serde_json::from_slice::<RecordHead>(&head).ok().map(|head| head.stored)
}

/// The guarded append: cuts a cut-off record, writes the page as one line and syncs it.
fn append(folder: &Path, name: &str, after: Option<LogCursor>, page: &LogPage) -> Result<u64, OutputError> {
    let Tail { end, length } = log_tail(folder, name)?;
    if end.cursor != after {
        let show = |cursor: Option<LogCursor>| cursor.map_or_else(|| "none".to_owned(), |c| c.to_string());
        return Err(OutputError::new(
            OutputErrorKind::Conflict,
            format!("logs of {name}: the stored cursor is {}, not {}", show(end.cursor), show(after)),
        ));
    }
    let stored = Stored { lines: end.lines + page.lines.len() as u64, bytes: end.bytes + page.text_bytes() };
    let mut record = serde_json::to_vec(&RecordOut { next: &page.next, stored, cut: page.cut, lines: &page.lines })
        .map_err(|e| OutputError::new(OutputErrorKind::Other, format!("logs of {name}: {e}")))?;
    record.push(b'\n');
    let io = |error: io::Error| unavailable(name, "appending to the log", &error);
    make_dirs(folder).map_err(io)?;
    let path = folder.join(LOGS);
    let new = !path.try_exists().map_err(io)?;
    let mut file = OpenOptions::new().write(true).create(true).truncate(false).open(&path).map_err(io)?;
    if file.metadata().map_err(io)?.len() != length {
        file.set_len(length).map_err(io)?;
    }
    file.seek(SeekFrom::Start(length)).map_err(io)?;
    file.write_all(&record).map_err(io)?;
    file.sync_data().map_err(io)?;
    if new {
        sync_dir(folder).map_err(io)?;
    }
    Ok(stored.lines)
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

/// The contents of the file at the cleaned `path`, opened, with its entry; `None` when none is stored there.
fn open_blob(folder: &Path, name: &str, path: &str) -> Result<Option<(File, Entry)>, OutputError> {
    let Some(entry) = read_index(folder, name)?.remove(path) else { return Ok(None) };
    let failed = |error: io::Error| match error.kind() {
        ErrorKind::NotFound => damaged(name, format!("the contents of {path} are missing")),
        _ => unavailable(name, &format!("reading {path}"), &error),
    };
    let blob = File::open(folder.join(BLOBS).join(&entry.sha256)).map_err(failed)?;
    let size = blob.metadata().map_err(failed)?.len();
    if size != entry.size {
        return Err(damaged(name, format!("the contents of {path} have {size} bytes, not {}", entry.size)));
    }
    Ok(Some((blob, entry)))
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

/// Sets its flag when it is dropped.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Removes the old container folders in `containers` but the `spared` ones, until `stopped` is set: see
/// [`FolderOutputStore::expire_except`].
fn expire_in(
    containers: &Path,
    max_age: Duration,
    spared: &dyn Fn(&str) -> bool,
    stopped: &AtomicBool,
) -> Result<u64, OutputError> {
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
        if stopped.load(Ordering::Relaxed) {
            break;
        }
        let expired = (|| {
            let entry = entry.map_err(|e| failed("listing the container folders".to_owned(), e))?;
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str().filter(|name| is_safe_name(name) && !spared(name)) else {
                return Ok(false);
            };
            let what = || format!("the container folder {name}");
            // `file_type` does not follow a link.
            if !entry.file_type().map_err(|e| failed(what(), e))?.is_dir() {
                return Ok(false);
            }
            let folder = containers.join(name);
            if !is_old(&folder, max_age).map_err(|e| failed(what(), e))? {
                return Ok(false);
            }
            let _guard = lock(&folder).write().unwrap_or_else(PoisonError::into_inner);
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

/// The lock of a container folder, shared by every store value in the process.
fn lock(folder: &Path) -> &'static RwLock<()> {
    let mut hasher = DefaultHasher::new();
    folder.hash(&mut hasher);
    &LOCKS[(hasher.finish() % LOCKS.len() as u64) as usize]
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
