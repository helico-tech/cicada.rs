//! A store for container outputs that the host provides: [`OutputStore`], keyed by container name, holds a container's
//! log lines with their log cursor and its output files, outside the container. With it, its types, its error
//! [`OutputError`] and the input rules every store applies, [`check_container_name`] and [`clean_output_path`]. The
//! store on files, [`FolderOutputStore`], for production; behind the feature `objects`, `ObjectOutputStore`, the store
//! on a host's object store that several nodes share. Behind the feature `testing`, the in-memory `MemoryOutputStore`
//! and the conformance check `check_output_store`.

#[cfg(any(test, feature = "testing"))]
mod check;
mod folder;
#[cfg(any(test, feature = "testing"))]
mod memory;
#[cfg(feature = "objects")]
mod objects;

use std::fmt;
use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;
use futures::{Stream, stream};
use sha2::{Digest, Sha256};

#[cfg(any(test, feature = "testing"))]
pub use check::check_output_store;
pub use folder::FolderOutputStore;
#[cfg(any(test, feature = "testing"))]
pub use memory::MemoryOutputStore;
#[cfg(feature = "objects")]
pub use objects::ObjectOutputStore;

use crate::actor::MAX_NAME_LENGTH;
use crate::{CopyFile, LogCursor, LogLine, LogPage};

/// The rule of [`OutputStore::keeps`]: false for a line that the store drops. It looks at the line alone, so that it
/// gives the same answer for it on every node.
pub type LineRule = Arc<dyn Fn(&LogLine) -> bool + Send + Sync>;

/// Where a host keeps a container's outputs, keyed by the container's name, so one store serves every job. Used as
/// `Arc<dyn OutputStore>`.
///
/// **One write for lines and cursor.** [`append_logs`](Self::append_logs) stores a page's lines and its cursor together
/// or not at all, and only when the stored cursor equals the one the writer read before. So a writer that crashed after
/// a write reads the cursor again with [`log_end`](Self::log_end) and goes on without a repeated or lost line, and two
/// writers of one container cannot interleave: the second fails with [`OutputErrorKind::Conflict`].
///
/// **Input rules.** A container name and a file path can come from a user, such as through a host's HTTP route. Every
/// method first checks the name with [`check_container_name`] and a path with [`clean_output_path`], and fails with
/// [`OutputErrorKind::Invalid`] before it touches anything. Paths that differ only in empty and `.` parts, such as
/// `/a`, `//a` and `/./a`, are one file.
///
/// **Case.** Paths differ by case: `/out/Job` and `/out/job` are two files, and so are the containers `Job` and `job`.
/// A store on a case-insensitive file system, such as the defaults of macOS and Windows, must not map them to one
/// file or folder: keep them apart, for example by encoding the names, or the second write replaces the first.
///
/// **What a store promises that no test proves.** That a write is all or nothing also after a crash of the process,
/// and that the guard of `append_logs` holds under writers in parallel, also on other nodes. `check_output_store`
/// (feature `testing`) checks every other rule.
///
/// After [`remove`](Self::remove), a container starts afresh: its cursor is `None` again.
#[async_trait]
pub trait OutputStore: Send + Sync + 'static {
    /// The stored cursor, `None` when nothing is stored, the number of stored lines and the bytes of their texts, and
    /// whether the log is cut. A writer calls it before each read of the runtime's log, so its cost must not grow with
    /// the stored log.
    async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError>;

    /// Stores the lines of `page` and its `next` cursor in one write, when the stored cursor equals `after` (`None` for
    /// a container with nothing stored), and gives the number of stored lines after the write. Otherwise it fails with
    /// [`OutputErrorKind::Conflict`] and stores nothing. An empty page stores its cursor alone: the archiver and the
    /// container actor start each log with one, whose cursor is another for each start, so an old log's first append that
    /// comes after a [`remove`](Self::remove) fails with `Conflict`. The page's [`cut`](LogPage::cut) is stored with it:
    /// [`log_end`](Self::log_end) gives that of the last append.
    async fn append_logs(&self, container: &str, after: Option<&LogCursor>, page: &LogPage)
    -> Result<u64, OutputError>;

    /// The rule by which [`append_logs`](Self::append_logs) keeps a line of a page, for a store that drops some.
    /// `None`, the default, keeps every line. A reader that follows a container counts by it which number the next line
    /// has in this store, so that it can go on from here without a lost or repeated line. A store that wraps another
    /// one passes the call on, and one that drops lines of its own before the other sees them gives a rule that asks
    /// both.
    fn keeps(&self) -> Option<LineRule> {
        None
    }

    /// Up to `limit` stored lines from line number `from` (0-based, in stored order), each with its number; none past
    /// the end.
    async fn read_logs(&self, container: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError>;

    /// Stores `file` under the container at its cleaned path, replacing one at the same path. The store takes what it
    /// is given: the limits are those of [`copy_out`](crate::ContainerRuntime::copy_out).
    async fn put_file(&self, container: &str, file: &CopyFile) -> Result<(), OutputError>;

    /// The stored files of the container, in the byte order of their cleaned paths.
    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError>;

    /// The stored file at `path`, with its cleaned path, or `None`.
    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError>;

    /// The stored file at `path` as [`read_file`](Self::read_file) finds it, opened: its size, and its contents part by
    /// part, so that a large file need not be in memory whole. The download of a file over HTTP and the transcript of an
    /// ended agent run read it. The default reads the whole file. A store that wraps another one passes the call on, or
    /// each download and each reader of a transcript holds the whole file.
    async fn open_file(&self, container: &str, path: &str) -> Result<Option<OpenFile>, OutputError> {
        Ok(self.read_file(container, path).await?.map(OpenFile::from))
    }

    /// Deletes the container's lines, cursor and files; `Ok` when nothing is stored.
    async fn remove(&self, container: &str) -> Result<(), OutputError>;
}

/// The end of a container's stored log, from [`OutputStore::log_end`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogEnd {
    /// The stored cursor, the `after` of the next [`append_logs`](OutputStore::append_logs); `None` when nothing is
    /// stored. To read the container's log on, give the runtime [`read_from`](Self::read_from), not this: a log that was
    /// started and has no page yet has a cursor that no runtime made.
    pub cursor: Option<LogCursor>,
    /// How many lines are stored.
    pub lines: u64,
    /// The bytes of the stored lines' texts together, in UTF-8.
    pub bytes: u64,
    /// Whether the log is cut: a writer stopped at its cap, and the container's log had more lines.
    pub cut: bool,
}

impl LogEnd {
    /// The end at `cursor` after `lines` lines with `bytes` bytes of text, not cut.
    pub fn new(cursor: Option<LogCursor>, lines: u64, bytes: u64) -> Self {
        Self { cursor, lines, bytes, cut: false }
    }

    /// Where to read the container's log on from after what is stored: the cursor for
    /// [`logs_since`](crate::ContainerRuntime::logs_since) and [`follow_logs`](crate::ContainerRuntime::follow_logs).
    /// `None`, the first line, also when the log was started and has no page of the runtime yet.
    pub fn read_from(&self) -> Option<LogCursor> {
        self.cursor.filter(|cursor| !cursor.is_new_start())
    }
}

/// A stored log line and its number, from [`OutputStore::read_logs`].
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredLine {
    /// Its line number: 0-based, in stored order.
    pub number: u64,
    /// The line.
    pub line: LogLine,
}

impl StoredLine {
    /// The line `line` numbered `number`.
    pub fn new(number: u64, line: LogLine) -> Self {
        Self { number, line }
    }
}

/// A stored file without its contents, from [`OutputStore::files`].
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredFile {
    /// Its cleaned absolute path in the container.
    pub path: String,
    /// Its length in bytes.
    pub size: u64,
    /// Its permission bits.
    pub mode: u32,
}

impl StoredFile {
    /// The file at `path` of `size` bytes with `mode`.
    pub fn new(path: impl Into<String>, size: u64, mode: u32) -> Self {
        Self { path: path.into(), size, mode }
    }
}

/// The contents of an [`OpenFile`], in parts of any size; an error is the last item.
pub type FileContents = Pin<Box<dyn Stream<Item = Result<Vec<u8>, OutputError>> + Send>>;

/// A stored file opened to be read part by part, from [`OutputStore::open_file`].
#[non_exhaustive]
pub struct OpenFile {
    /// Its cleaned absolute path in the container.
    pub path: String,
    /// Its length in bytes, that of all parts of the contents together.
    pub size: u64,
    /// Its permission bits.
    pub mode: u32,
    /// Its contents.
    pub contents: FileContents,
}

impl OpenFile {
    /// The file at `path` of `size` bytes with `mode`, which `contents` gives.
    pub fn new(
        path: impl Into<String>,
        size: u64,
        mode: u32,
        contents: impl Stream<Item = Result<Vec<u8>, OutputError>> + Send + 'static,
    ) -> Self {
        Self { path: path.into(), size, mode, contents: Box::pin(contents) }
    }
}

impl From<CopyFile> for OpenFile {
    /// The file with its contents as one part.
    fn from(file: CopyFile) -> Self {
        let size = file.contents.len() as u64;
        Self::new(file.path, size, file.mode, stream::iter([Ok(file.contents)]))
    }
}

impl fmt::Debug for OpenFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { path, size, mode, .. } = self;
        f.debug_struct("OpenFile").field("path", path).field("size", size).field("mode", mode).finish_non_exhaustive()
    }
}

/// An error of an [`OutputStore`] call: its kind and a message from the store.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{kind}: {message}")]
pub struct OutputError {
    /// What went wrong, and with it whether a retry can help.
    pub kind: OutputErrorKind,
    /// The store's description.
    pub message: String,
}

impl OutputError {
    /// An error of `kind` with `message`.
    pub fn new(kind: OutputErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    /// True only for [`OutputErrorKind::Unavailable`].
    pub fn is_retryable(&self) -> bool {
        self.kind == OutputErrorKind::Unavailable
    }
}

/// The kind of an [`OutputError`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutputErrorKind {
    /// A container name or a file path outside the input rules.
    Invalid,
    /// An [`append_logs`](OutputStore::append_logs) whose `after` is not the stored cursor.
    Conflict,
    /// The store could not be reached, or timed out; the only kind a retry is expected to cure.
    Unavailable,
    /// Anything else the store reports.
    Other,
}

impl fmt::Display for OutputErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Invalid => "invalid",
            Self::Conflict => "conflict",
            Self::Unavailable => "unavailable",
            Self::Other => "error",
        })
    }
}

/// The container name `name`, or [`OutputErrorKind::Invalid`] unless it follows the container actor's rule: a letter
/// or digit first, then only `A-Za-z0-9_.-`, and at most 200 characters. So a name holds no `/` and is never `..`.
///
/// ```
/// use cicada_containers::check_container_name;
///
/// assert_eq!(check_container_name("ci-job-1.a_b")?, "ci-job-1.a_b");
/// assert!(check_container_name("../x").is_err());
/// assert!(check_container_name("a/b").is_err());
/// assert!(check_container_name(&"a".repeat(201)).is_err());
/// # Ok::<(), cicada_containers::OutputError>(())
/// ```
pub fn check_container_name(name: &str) -> Result<&str, OutputError> {
    let mut chars = name.chars();
    let valid = name.len() <= MAX_NAME_LENGTH
        && chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if valid {
        Ok(name)
    } else {
        Err(OutputError::new(
            OutputErrorKind::Invalid,
            format!(
                "{name:?} is not a container name: a letter or a digit first, then only A-Za-z0-9_.-, and at most \
                 {MAX_NAME_LENGTH} characters"
            ),
        ))
    }
}

/// The cleaned form of the file path `path`: absolute, with its empty and `.` parts dropped, such as `/a/b` for
/// `//a/./b/`. [`OutputErrorKind::Invalid`] for a relative path, a `..` part or no part at all, the rule of
/// [`copy_out`](crate::ContainerRuntime::copy_out), and for a control character (NUL included) in a part, which a
/// container's file name can hold but a store need not keep.
///
/// ```
/// use cicada_containers::clean_output_path;
///
/// assert_eq!(clean_output_path("//out/./a.txt")?, "/out/a.txt");
/// assert!(clean_output_path("/out/../../etc/passwd").is_err());
/// assert!(clean_output_path("out/a.txt").is_err());
/// assert!(clean_output_path("/").is_err());
/// assert!(clean_output_path("/out/a\0b").is_err());
/// # Ok::<(), cicada_containers::OutputError>(())
/// ```
pub fn clean_output_path(path: &str) -> Result<String, OutputError> {
    let invalid = |why: &str| OutputError::new(OutputErrorKind::Invalid, format!("{path:?} {why}"));
    if !path.starts_with('/') {
        return Err(invalid("is a relative path"));
    }
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty() && *part != ".").collect();
    if parts.contains(&"..") {
        return Err(invalid("has a `..` part"));
    }
    if parts.is_empty() {
        return Err(invalid("names no file"));
    }
    if path.chars().any(char::is_control) {
        return Err(invalid("has a control character"));
    }
    Ok(parts.iter().fold(String::with_capacity(path.len()), |mut clean, part| {
        clean.push('/');
        clean.push_str(part);
        clean
    }))
}

/// How many characters of the container name a safe name keeps, and how many hex digits of its hash follow.
const NAME_PREFIX: usize = 64;
const NAME_HASH: usize = 16;

/// Every container name that starts with `prefix` has a [`stored_name`] that starts with this string. The server
/// spares such outputs when it does not know a run's container yet. Case folding and truncation can spare others too.
pub fn stored_prefix(prefix: &str) -> String {
    prefix.chars().take(NAME_PREFIX).collect::<String>().to_ascii_lowercase()
}

/// The name that [`FolderOutputStore`] and `ObjectOutputStore` keep the outputs of `container` under, as a folder or a
/// part of an object key: the container name's first 64 characters in lower case, `-`, and 16 hex digits of the SHA-256
/// of the whole name. So `Job` and `job` stay apart where case is not kept.
pub fn stored_name(container: &str) -> String {
    let mut name = stored_prefix(container);
    name.push('-');
    name.push_str(&hex(container.as_bytes())[..NAME_HASH]);
    name
}

/// Whether `name` is one [`stored_name`] can make: `[a-z0-9][a-z0-9_.-]{0,63}-[0-9a-f]{16}`.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LogStream;

    #[test]
    fn a_name_follows_the_container_actor_rule() {
        for good in ["a", "0", "ci-job-1", "A.b_c-9"] {
            assert_eq!(check_container_name(good).unwrap(), good);
        }
        for bad in ["", "..", ".a", "-a", "_a", "a/b", "../x", "a b", "a:b", "é", "a\0"] {
            assert_eq!(check_container_name(bad).unwrap_err().kind, OutputErrorKind::Invalid, "{bad:?}");
        }
        assert!(check_container_name(&"a".repeat(200)).is_ok(), "200 characters");
        let long = check_container_name(&"a".repeat(201)).unwrap_err();
        assert_eq!(long.kind, OutputErrorKind::Invalid);
        assert!(long.message.ends_with("at most 200 characters"), "{long}");
    }

    #[test]
    fn a_stored_name_starts_with_the_stored_prefix() {
        let base = "Ab".repeat(31);
        let lower = "ab".repeat(31);
        for (tail, kept) in [("C", "c"), ("CD", "cd"), ("CDE", "cd")] {
            let prefix = format!("{base}{tail}");
            let stored = stored_prefix(&prefix);
            assert_eq!(stored, format!("{lower}{kept}"));
            assert!(stored_name(&format!("{prefix}job-1")).starts_with(&stored));
        }
    }

    #[test]
    fn a_path_is_cleaned_or_invalid() {
        for (path, clean) in
            [("/a", "/a"), ("//a", "/a"), ("/./a", "/a"), ("/out//x/./y/", "/out/x/y"), ("/a..b", "/a..b")]
        {
            assert_eq!(clean_output_path(path).unwrap(), clean, "{path:?}");
        }
        for bad in ["", "a", "./a", "../x", "/", "//", "/./", "/a/../b", "/out/../../etc/passwd", "/.."] {
            assert_eq!(clean_output_path(bad).unwrap_err().kind, OutputErrorKind::Invalid, "{bad:?}");
        }
        for bad in ["/out/a\0b", "/out\n/a", "/out/\u{1b}[31m", "/a\u{7f}", "/a\u{85}"] {
            let error = clean_output_path(bad).unwrap_err();
            assert_eq!(error.kind, OutputErrorKind::Invalid, "{bad:?}");
            assert!(error.message.ends_with("has a control character"), "{error}");
        }
    }

    #[test]
    fn a_started_log_is_read_from_the_first_line() {
        let from = |cursor| LogEnd::new(cursor, 0, 0).read_from();
        assert_eq!(from(None), None);
        assert_eq!(from(Some(LogCursor::new_start())), None);
        for cursor in ["0:0", "0:1", "1764000000:3"].map(|text| text.parse().unwrap()) {
            assert_eq!(from(Some(cursor)), Some(cursor), "a runtime's own");
        }
    }

    #[test]
    fn only_an_unavailable_store_is_retryable() {
        assert!(OutputError::new(OutputErrorKind::Unavailable, "down").is_retryable());
        for kind in [OutputErrorKind::Invalid, OutputErrorKind::Conflict, OutputErrorKind::Other] {
            assert!(!OutputError::new(kind, "x").is_retryable(), "{kind:?}");
        }
        assert_eq!(OutputError::new(OutputErrorKind::Conflict, "stale").to_string(), "conflict: stale");
    }

    #[test]
    fn a_log_line_has_a_serde_form() {
        let line = LogLine::new(cicada::time::from_micros(1_764_000_000_123_456), LogStream::Err, "boom");
        let json = serde_json::to_value(&line).unwrap();
        assert_eq!(json, serde_json::json!({"time": "2025-11-24T16:00:00.123456Z", "stream": "err", "text": "boom"}));
        assert_eq!(serde_json::from_value::<LogLine>(json).unwrap(), line);
        assert_eq!(serde_json::to_value(LogStream::Out).unwrap(), "out");
        assert!(serde_json::from_value::<LogStream>("stdout".into()).is_err());
    }
}
