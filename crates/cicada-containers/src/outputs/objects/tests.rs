use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use futures::future::BoxFuture;
use futures::stream::BoxStream;
use object_store::local::LocalFileSystem;
use object_store::memory::InMemory;
use object_store::{
    CopyOptions, GetResult, ListResult, MultipartUpload, PutMultipartOptions, PutOptions, PutResult, Result as OsResult,
};
use tempfile::TempDir;
use tokio::task::JoinHandle;
use tokio::time::sleep;

use super::*;
use crate::{
    ArchiveSettings, ContainerRuntime, ContainerSpec, FakeRuntime, LogArchiver, LogStream, PREFIX_LABEL,
    check_output_store,
};

const PREFIX: &str = "outputs";
const SECOND: Duration = Duration::from_secs(1);

fn cursor(text: &str) -> LogCursor {
    text.parse().unwrap()
}

fn line(text: &str) -> LogLine {
    LogLine::new(cicada::time::from_micros(1_764_000_000_000_000), LogStream::Out, text)
}

fn page(texts: &[&str], next: &str) -> LogPage {
    LogPage::new(texts.iter().map(|t| line(t)).collect(), cursor(next))
}

fn memory() -> Arc<dyn ObjectStore> {
    Arc::new(InMemory::new())
}

fn local() -> (TempDir, Arc<dyn ObjectStore>) {
    let root = tempfile::tempdir().unwrap();
    let store = LocalFileSystem::new_with_prefix(root.path()).unwrap();
    (root, Arc::new(store))
}

/// Every key under the object store, sorted, with each generation id written `<gen>`.
async fn keys(store: &Arc<dyn ObjectStore>) -> Vec<String> {
    let listed: Vec<ObjectMeta> = store.list(None).try_collect().await.unwrap();
    let mut keys: Vec<String> = listed
        .into_iter()
        .map(|meta| {
            meta.location
                .parts()
                .map(|p| if is_id(p.as_ref()) { "<gen>".to_owned() } else { p.as_ref().to_owned() })
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect();
    keys.sort();
    keys
}

async fn get(store: &Arc<dyn ObjectStore>, key: &str) -> Vec<u8> {
    store.get(&Path::from(key)).await.unwrap().bytes().await.unwrap().to_vec()
}

/// The texts of `read_logs(container, from, limit)`.
async fn texts(store: &ObjectOutputStore, container: &str, from: u64, limit: u32) -> Vec<(u64, String)> {
    let lines = store.read_logs(container, from, limit).await.unwrap();
    lines.into_iter().map(|stored| (stored.number, stored.line.text)).collect()
}

/// The root key of `container` under [`PREFIX`].
fn root(container: &str) -> String {
    format!("{PREFIX}/containers/{}", stored_name(container))
}

/// A request to the object store, as [`Wrapped`] records it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Get,
    Create,
    Overwrite,
    List,
    Delete,
}

/// What a hook does: runs before or after the call, given the request, its key and the inner store; an error it gives
/// is the call's result (after the inner call, when it runs after).
type Hook = Arc<dyn Fn(Op, String, Arc<dyn ObjectStore>) -> BoxFuture<'static, Option<Error>> + Send + Sync>;

/// An object store that records each request and runs hooks around them.
#[derive(Debug)]
struct Wrapped {
    inner: Arc<dyn ObjectStore>,
    log: Arc<Mutex<Vec<(Op, String)>>>,
    before: Hooks,
    after: Hooks,
}

#[derive(Default)]
struct Hooks(Mutex<Option<Hook>>);

impl fmt::Debug for Hooks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Hooks")
    }
}

impl Hooks {
    fn set(&self, hook: Hook) {
        *self.0.lock().unwrap() = Some(hook);
    }

    fn get(&self) -> Option<Hook> {
        self.0.lock().unwrap().clone()
    }
}

impl Wrapped {
    fn new(inner: Arc<dyn ObjectStore>) -> Arc<Self> {
        Arc::new(Self { inner, log: Arc::default(), before: Hooks::default(), after: Hooks::default() })
    }

    /// The requests since the last call.
    fn take(&self) -> Vec<(Op, String)> {
        std::mem::take(&mut self.log.lock().unwrap())
    }

    /// How many requests since the last call.
    fn count(&self) -> usize {
        self.take().len()
    }

    async fn call<T>(&self, op: Op, key: &Path, run: impl Future<Output = OsResult<T>>) -> OsResult<T> {
        self.log.lock().unwrap().push((op, key.to_string()));
        if let Some(hook) = self.before.get()
            && let Some(error) = hook(op, key.to_string(), Arc::clone(&self.inner)).await
        {
            return Err(error);
        }
        let result = run.await?;
        if let Some(hook) = self.after.get()
            && let Some(error) = hook(op, key.to_string(), Arc::clone(&self.inner)).await
        {
            return Err(error);
        }
        Ok(result)
    }
}

impl fmt::Display for Wrapped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Wrapped({})", self.inner)
    }
}

#[async_trait]
impl ObjectStore for Wrapped {
    async fn put_opts(&self, location: &Path, payload: PutPayload, opts: PutOptions) -> OsResult<PutResult> {
        let op = if opts.mode == PutMode::Create { Op::Create } else { Op::Overwrite };
        self.call(op, location, self.inner.put_opts(location, payload, opts)).await
    }

    async fn put_multipart_opts(
        &self,
        location: &Path,
        opts: PutMultipartOptions,
    ) -> OsResult<Box<dyn MultipartUpload>> {
        self.inner.put_multipart_opts(location, opts).await
    }

    async fn get_opts(&self, location: &Path, options: GetOptions) -> OsResult<GetResult> {
        self.call(Op::Get, location, self.inner.get_opts(location, options)).await
    }

    fn delete_stream(&self, locations: BoxStream<'static, OsResult<Path>>) -> BoxStream<'static, OsResult<Path>> {
        let (log, before, inner) = (Arc::clone(&self.log), self.before.get(), Arc::clone(&self.inner));
        let locations = locations.then(move |location| {
            let (log, before, inner) = (Arc::clone(&log), before.clone(), Arc::clone(&inner));
            async move {
                let location = location?;
                log.lock().unwrap().push((Op::Delete, location.to_string()));
                if let Some(hook) = before
                    && let Some(error) = hook(Op::Delete, location.to_string(), inner).await
                {
                    return Err(error);
                }
                Ok(location)
            }
        });
        self.inner.delete_stream(locations.boxed())
    }

    fn list(&self, prefix: Option<&Path>) -> BoxStream<'static, OsResult<ObjectMeta>> {
        let key = prefix.map(Path::to_string).unwrap_or_default();
        self.log.lock().unwrap().push((Op::List, key.clone()));
        let (before, inner, prefix) = (self.before.get(), Arc::clone(&self.inner), prefix.cloned());
        stream::once(async move {
            if let Some(hook) = before
                && let Some(error) = hook(Op::List, key, Arc::clone(&inner)).await
            {
                return stream::iter([Err(error)]).boxed();
            }
            inner.list(prefix.as_ref())
        })
        .flatten()
        .boxed()
    }

    async fn list_with_delimiter(&self, prefix: Option<&Path>) -> OsResult<ListResult> {
        let key = prefix.cloned().unwrap_or_default();
        self.call(Op::List, &key, self.inner.list_with_delimiter(prefix)).await
    }

    async fn copy_opts(&self, from: &Path, to: &Path, options: CopyOptions) -> OsResult<()> {
        self.inner.copy_opts(from, to, options).await
    }
}

/// A hook that runs `act` once, for the first request of `op` whose key holds `part`.
fn once<F>(op: Op, part: &'static str, act: F) -> Hook
where
    F: Fn(String, Arc<dyn ObjectStore>) -> BoxFuture<'static, Option<Error>> + Send + Sync + 'static,
{
    let fired = AtomicUsize::new(0);
    Arc::new(move |seen, key, inner| {
        if seen == op && key.contains(part) && fired.fetch_add(1, Ordering::SeqCst) == 0 {
            act(key, inner)
        } else {
            Box::pin(async { None })
        }
    })
}

fn already_exists(key: &str) -> Error {
    Error::AlreadyExists { path: key.to_owned(), source: "exists".into() }
}

fn wrapped() -> (Arc<Wrapped>, ObjectOutputStore) {
    let wrapped = Wrapped::new(memory());
    let store = ObjectOutputStore::new(Arc::clone(&wrapped) as Arc<dyn ObjectStore>, PREFIX);
    (wrapped, store)
}

// ---- Task 1: keys, layout and errors ----

#[tokio::test]
async fn a_small_state_has_the_pinned_layout() {
    let inner = memory();
    let store = ObjectOutputStore::new(Arc::clone(&inner), PREFIX);
    assert_eq!(store.append_logs("Job", None, &page(&["one", "two"], "1:2")).await.unwrap(), 2);
    assert_eq!(store.append_logs("Job", Some(&cursor("1:2")), &page(&["three"], "2:1")).await.unwrap(), 3);
    let mut file = CopyFile::new("/out/a", "x");
    file.mode = 0o600;
    store.put_file("Job", &file).await.unwrap();

    let c = "outputs/containers/job-ad617a0fdd57e3f4";
    let block = "log/00000000000000000000.00000000000000000000";
    let path_hash = hex(b"/out/a");
    assert_eq!(
        keys(&inner).await,
        [
            format!("{c}/<gen>/files/{path_hash}"),
            format!("{c}/<gen>/{block}/00000000000000000000.00000000000000000000"),
            format!("{c}/<gen>/{block}/00000000000000000001.00000000000000000002"),
            format!("{c}/gen"),
        ]
    );
    let id = String::from_utf8(get(&inner, &format!("{c}/gen")).await).unwrap();
    assert!(is_id(&id), "{id}");
    let first: serde_json::Value = serde_json::from_slice(
        &get(&inner, &format!("{c}/{id}/{block}/00000000000000000000.00000000000000000000")).await,
    )
    .unwrap();
    assert!(is_id(first["call"].as_str().unwrap()));
    assert_eq!(first["next"], "1:2");
    assert_eq!((&first["bytes"], first.get("cut")), (&serde_json::json!(6), None), "`cut` only when it is");
    assert_eq!(first["lines"][1], serde_json::json!({"time": "2025-11-24T16:00:00Z", "stream": "out", "text": "two"}));
    assert_eq!(get(&inner, &format!("{c}/{id}/files/{path_hash}")).await, b"{\"path\":\"/out/a\",\"mode\":384}\nx");
}

/// A value that remembers nothing reads `bytes` and `cut` from the last page; a page of an earlier version has neither.
#[tokio::test]
async fn a_cold_value_reads_the_bytes_and_the_cut_of_the_last_page() {
    let inner = memory();
    let cold = || ObjectOutputStore::new(Arc::clone(&inner), PREFIX);
    let mut first = page(&["one"], "1:1");
    first.cut = true;
    cold().append_logs("Job", None, &first).await.unwrap();
    let mut end = LogEnd::new(Some(cursor("1:1")), 1, 3);
    end.cut = true;
    assert_eq!(cold().log_end("Job").await.unwrap(), end);

    let listed: Vec<ObjectMeta> = inner.list(None).try_collect().await.unwrap();
    let key = listed.iter().map(|meta| meta.location.to_string()).find(|key| key.contains("/log/")).unwrap();
    let mut old: serde_json::Value = serde_json::from_slice(&get(&inner, &key).await).unwrap();
    old.as_object_mut().unwrap().retain(|field, _| field != "bytes" && field != "cut");
    inner.put(&Path::from(key), PutPayload::from(old.to_string())).await.unwrap();
    assert_eq!(cold().log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("1:1")), 1, 0));
    assert_eq!(cold().append_logs("Job", Some(&cursor("1:1")), &page(&["two"], "2:1")).await.unwrap(), 2);
    assert_eq!(cold().log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("2:1")), 2, 3));
}

#[tokio::test]
async fn a_page_rolls_into_the_next_block_after_1000_pages() {
    let inner = memory();
    let store = ObjectOutputStore::new(Arc::clone(&inner), PREFIX);
    let mut after = None;
    for i in 0..1002u64 {
        // Every third page is empty: its cursor moves alone.
        let texts: Vec<String> = if i % 3 == 2 { Vec::new() } else { vec![format!("l{i}")] };
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let next = format!("{}:0", i + 1);
        store.append_logs("Job", after.as_ref(), &page(&texts, &next)).await.unwrap();
        after = Some(cursor(&next));
    }
    let lines = (0..1002u64).filter(|i| i % 3 != 2).count() as u64;
    let bytes = (0..1002u64).filter(|i| i % 3 != 2).map(|i| format!("l{i}").len() as u64).sum();
    assert_eq!(store.log_end("Job").await.unwrap(), LogEnd::new(after, lines, bytes));
    let blocks: Vec<String> =
        keys(&inner).await.iter().filter_map(|k| k.split('/').nth(5).map(str::to_owned)).collect();
    // Pages 0 to 999 hold 667 lines, so block 1 starts after them.
    assert!(blocks.contains(&"00000000000000000001.00000000000000000667".to_owned()), "{:?}", blocks.last());
    let all: Vec<(u64, String)> =
        (0..1002u64).filter(|i| i % 3 != 2).map(|i| format!("l{i}")).enumerate().map(|(n, t)| (n as u64, t)).collect();
    assert_eq!(texts(&store, "Job", 664, 5).await, all[664..], "a read across the blocks");
    assert_eq!(texts(&store, "Job", 0, 1000).await, all);
    assert_eq!(texts(&store, "Job", lines, 5).await, []);
}

#[test]
fn a_part_parses_only_as_written() {
    assert_eq!(part(1, 22), "00000000000000000001.00000000000000000022");
    assert_eq!(parse_part(&part(u64::MAX, 0)), Some((u64::MAX, 0)));
    for bad in [
        "1.2",
        "00000000000000000001",
        "00000000000000000001.0000000000000000002x",
        "99999999999999999999.00000000000000000000",
    ] {
        assert_eq!(parse_part(bad), None, "{bad}");
    }
    assert_eq!(PageAt::FIRST.after(3), PageAt { seq: 1, first: 3, block_first: 0 });
    let last = PageAt { seq: 999, first: 50, block_first: 0 };
    assert_eq!(last.after(2), PageAt { seq: 1000, first: 52, block_first: 52 });
    assert_eq!(last.after(2).after(1), PageAt { seq: 1001, first: 53, block_first: 52 });
}

fn generic(source: impl StdError + Send + Sync + 'static) -> Error {
    Error::Generic { store: "test", source: Box::new(source) }
}

/// An error that wraps another, as a client's error wraps the I/O error under it.
#[derive(Debug, thiserror::Error)]
#[error("wrapped at /secret/host/path")]
struct Wrapper(#[source] io::Error);

#[test]
fn errors_map_by_cause() {
    let c = Keys { name: "Job", root: Path::from("outputs/containers/job") };
    let timed_out = c.failed("reading", Call::Get, generic(io::Error::from(io::ErrorKind::TimedOut)));
    assert_eq!(timed_out.kind, OutputErrorKind::Unavailable);
    assert_eq!(timed_out.message, "outputs of Job: reading: the object store is unavailable: timed out");
    let deep = c.failed("reading", Call::Get, generic(Wrapper(io::Error::from(io::ErrorKind::ConnectionReset))));
    assert_eq!(deep.kind, OutputErrorKind::Unavailable, "an I/O error deeper in the chain counts");
    let denied = c.failed("reading", Call::Get, generic(io::Error::from(io::ErrorKind::PermissionDenied)));
    assert_eq!(denied.kind, OutputErrorKind::Other);
    assert_eq!(denied.message, "outputs of Job: reading: the object store failed: permission denied");
    let unsupported = c.failed("writing", Call::Overwrite, generic(io::Error::from(io::ErrorKind::Unsupported)));
    assert_eq!(unsupported.kind, OutputErrorKind::Other, "a file system without hard links");
    let none = c.failed("reading", Call::Get, generic(std::fmt::Error));
    assert_eq!(none.kind, OutputErrorKind::Other, "no I/O error: the store cannot tell");

    let not_implemented = || Error::NotImplemented { operation: "put".into(), implementer: "Http".into() };
    let create = c.failed("writing a log page", Call::Create, not_implemented());
    assert_eq!(create.kind, OutputErrorKind::Other);
    assert!(create.message.ends_with("does not support create-only writes (PutMode::Create)"), "{create}");
    let read = c.failed("reading", Call::Get, Error::NotSupported { source: "no".into() });
    assert_eq!(read.kind, OutputErrorKind::Other);
    assert!(read.message.ends_with("does not support reads"), "{read}");
    let list = c.failed("listing", Call::List, not_implemented());
    assert!(list.message.ends_with("does not support lists"), "{list}");

    let with_paths = [
        generic(Wrapper(io::Error::other("at /secret/host/path"))),
        Error::NotFound { path: "/secret/host/path".into(), source: "/secret/host/path".into() },
        Error::PermissionDenied { path: "/secret/host/path".into(), source: "/secret/host/path".into() },
        Error::Precondition { path: "/secret/host/path".into(), source: "/secret/host/path".into() },
    ];
    for error in with_paths {
        let mapped = c.failed("reading", Call::Get, error);
        assert_eq!(mapped.kind, OutputErrorKind::Other);
        assert!(!mapped.message.contains("secret"), "{mapped}");
        assert!(!mapped.message.contains("outputs/containers"), "{mapped}");
    }
}

#[tokio::test]
async fn a_failing_file_system_names_no_host_path() {
    let (root, inner) = local();
    let store = ObjectOutputStore::new(inner, PREFIX);
    // A file where the container's folder goes: every call under it fails.
    let containers = root.path().join(PREFIX).join("containers");
    std::fs::create_dir_all(&containers).unwrap();
    std::fs::write(containers.join(stored_name("Job")), "not a folder").unwrap();
    let error = store.put_file("Job", &CopyFile::new("/out/a", "x")).await.unwrap_err();
    let shown = root.path().to_string_lossy();
    assert!(!error.message.contains(shown.as_ref()), "{error}");
    assert!(!error.message.contains("containers/"), "{error}");
    assert!(error.message.starts_with("outputs of Job: "), "{error}");
}

#[tokio::test]
async fn a_store_without_create_only_writes_fails_with_other_and_stores_nothing() {
    let (wrapped, store) = wrapped();
    wrapped.before.set(Arc::new(|op, _, _| {
        Box::pin(async move {
            (op == Op::Create).then(|| Error::NotImplemented { operation: "put".into(), implementer: "Http".into() })
        })
    }));
    for error in [
        store.append_logs("Job", None, &page(&["x"], "1:1")).await.unwrap_err(),
        store.put_file("Job", &CopyFile::new("/out/a", "x")).await.unwrap_err(),
    ] {
        assert_eq!(error.kind, OutputErrorKind::Other);
        assert!(error.message.contains("create-only writes (PutMode::Create)"), "{error}");
    }
    assert_eq!(keys(&wrapped.inner).await, Vec::<String>::new(), "nothing stored");

    // With a generation there already, the page's write is the one refused.
    let id = new_id();
    wrapped.inner.put(&Path::from(format!("{}/gen", root("Job"))), PutPayload::from(id)).await.unwrap();
    let error = store.append_logs("Job", None, &page(&["x"], "1:1")).await.unwrap_err();
    assert!(error.message.contains("writing a log page: the object store does not support create-only"), "{error}");
    assert_eq!(keys(&wrapped.inner).await.len(), 1, "no page stored");
}

#[tokio::test]
async fn a_refused_read_names_the_call() {
    let (wrapped, store) = wrapped();
    wrapped.before.set(Arc::new(|op, _, _| {
        Box::pin(async move {
            (op == Op::Get).then(|| Error::NotImplemented { operation: "get".into(), implementer: "Test".into() })
        })
    }));
    let error = store.log_end("Job").await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Other);
    assert_eq!(error.message, "outputs of Job: reading the generation: the object store does not support reads");
}

#[tokio::test]
async fn a_transient_error_is_unavailable() {
    let (wrapped, store) = wrapped();
    wrapped.before.set(Arc::new(|_, _, _| Box::pin(async { Some(generic(io::Error::from(io::ErrorKind::TimedOut))) })));
    assert_eq!(store.log_end("Job").await.unwrap_err().kind, OutputErrorKind::Unavailable);
    assert!(store.files("Job").await.unwrap_err().is_retryable());
}

// ---- Task 2: the log ----

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn eight_appends_after_one_cursor_store_one_page() {
    let inner = memory();
    let first = ObjectOutputStore::new(Arc::clone(&inner), PREFIX);
    first.append_logs("Job", None, &page(&["start"], "1:1")).await.unwrap();
    let tasks: Vec<_> = (0..8)
        .map(|i| {
            let store = ObjectOutputStore::new(Arc::clone(&inner), PREFIX); // eight stores, as on eight nodes
            tokio::spawn(async move {
                let texts = [format!("a{i}"), format!("b{i}")];
                let page = page(&[&texts[0], &texts[1]], &format!("{}:2", 10 + i));
                (page.next, store.append_logs("Job", Some(&cursor("1:1")), &page).await)
            })
        })
        .collect();
    let mut won = Vec::new();
    for task in tasks {
        match task.await.unwrap() {
            (next, Ok(lines)) => won.push((next, lines)),
            (_, Err(error)) => assert_eq!(error.kind, OutputErrorKind::Conflict, "{error}"),
        }
    }
    assert_eq!(won.len(), 1, "{won:?}");
    let (next, lines) = won[0];
    assert_eq!(lines, 3);
    assert_eq!(first.log_end("Job").await.unwrap(), LogEnd::new(Some(next), 3, 9));
    assert_eq!(first.read_logs("Job", 0, 100).await.unwrap().len(), 3, "the lines are stored once");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_first_writers_start_one_generation() {
    for _ in 0..20 {
        let inner = memory();
        let tasks: Vec<_> = (0..2)
            .map(|i| {
                let store = ObjectOutputStore::new(Arc::clone(&inner), PREFIX);
                tokio::spawn(async move { store.append_logs("Job", None, &page(&["x"], &format!("{i}:1"))).await })
            })
            .collect();
        let mut results = Vec::new();
        for task in tasks {
            results.push(task.await.unwrap());
        }
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1, "{results:?}");
        assert!(results.iter().any(|r| r.as_ref().is_err_and(|e| e.kind == OutputErrorKind::Conflict)));
        let keys = keys(&inner).await;
        assert_eq!(keys.iter().filter(|k| k.ends_with("/gen")).count(), 1, "{keys:?}");
        assert_eq!(keys.len(), 2, "one generation, one page: {keys:?}");
    }
}

#[tokio::test]
async fn a_retried_write_that_landed_counts_as_stored() {
    let (wrapped, store) = wrapped();
    store.append_logs("Job", None, &page(&["a"], "1:1")).await.unwrap();
    // The page is stored, then the answer says it exists: a 5xx that object_store retried.
    wrapped.after.set(once(Op::Create, "/log/", |key, _| Box::pin(async move { Some(already_exists(&key)) })));
    assert_eq!(store.append_logs("Job", Some(&cursor("1:1")), &page(&["b", "c"], "2:2")).await.unwrap(), 3);
    assert_eq!(store.log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("2:2")), 3, 3));
}

#[tokio::test]
async fn a_racers_page_under_the_same_key_is_a_conflict() {
    let (wrapped, store) = wrapped();
    store.append_logs("Job", None, &page(&["a"], "1:1")).await.unwrap();
    let racer = ObjectOutputStore::new(Arc::clone(&wrapped.inner), PREFIX);
    wrapped.before.set(once(Op::Create, "/log/", move |_, _| {
        let racer = racer.clone();
        Box::pin(async move {
            racer.append_logs("Job", Some(&cursor("1:1")), &page(&["racer"], "5:1")).await.unwrap();
            None
        })
    }));
    let error = store.append_logs("Job", Some(&cursor("1:1")), &page(&["b"], "2:1")).await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Conflict, "{error}");
    assert_eq!(store.log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("5:1")), 2, 6));
    assert_eq!(texts(&store, "Job", 0, 10).await, [(0, "a".to_owned()), (1, "racer".to_owned())]);
}

#[tokio::test]
async fn a_cursor_on_a_fresh_container_is_a_conflict_that_writes_nothing() {
    let (wrapped, store) = wrapped();
    let error = store.append_logs("Job", Some(&cursor("1:1")), &page(&["x"], "2:1")).await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Conflict);
    assert_eq!(error.message, "logs of Job: the stored cursor is none, not 1:1");
    assert_eq!(wrapped.take(), [(Op::Get, format!("{}/gen", root("Job")))], "one read, no write");
}

#[tokio::test]
async fn an_append_that_overlaps_a_remove_runs_again_and_conflicts() {
    let (wrapped, store) = wrapped();
    store.append_logs("Job", None, &page(&["a"], "1:1")).await.unwrap();
    store.put_file("Job", &CopyFile::new("/out/a", "x")).await.unwrap();
    // A remove on another node runs between the page's write and the append's second read of the generation.
    wrapped.after.set(once(Op::Create, "/log/", |_, inner| {
        Box::pin(async move {
            ObjectOutputStore::new(inner, PREFIX).remove("Job").await.unwrap();
            None
        })
    }));
    wrapped.take();
    // The store remembers the end of its first append, so the first try lists nothing.
    let error = store.append_logs("Job", Some(&cursor("1:1")), &page(&["b"], "2:1")).await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Conflict, "{error}");
    let requests = wrapped.take();
    let ops: Vec<Op> = requests.iter().map(|(op, _)| *op).collect();
    assert_eq!(ops, [Op::Get, Op::Create, Op::Get, Op::Get], "the second try stops at the missing generation");
    assert!(requests[1].1.contains("/log/"), "{requests:?}");
    assert_eq!(store.log_end("Job").await.unwrap(), LogEnd::default(), "the container reads as fresh");
    assert_eq!(store.files("Job").await.unwrap(), []);
    assert_eq!(keys(&wrapped.inner).await, Vec::<String>::new());
}

#[tokio::test]
async fn a_generation_that_keeps_changing_fails_with_unavailable() {
    let (wrapped, store) = wrapped();
    let gen_key = Path::from(format!("{}/gen", root("Job")));
    let changes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&changes);
    wrapped.after.set(Arc::new(move |op, key, inner| {
        let gen_key = gen_key.clone();
        let counted = Arc::clone(&counted);
        Box::pin(async move {
            if op == Op::Create && key.contains("/log/") {
                counted.fetch_add(1, Ordering::SeqCst);
                inner.put(&gen_key, PutPayload::from(new_id())).await.unwrap();
            }
            None
        })
    }));
    let error = store.append_logs("Job", None, &page(&["x"], "1:1")).await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Unavailable, "{error}");
    assert!(error.message.contains("changed under each of 3 tries"), "{error}");
    assert_eq!(changes.load(Ordering::SeqCst), 3, "the third change fails it");
}

#[tokio::test]
async fn a_page_gone_after_already_exists_restarts_the_call() {
    let (wrapped, store) = wrapped();
    store.append_logs("Job", None, &page(&["a"], "1:1")).await.unwrap();
    // The page is written, then deleted before its GET, and the write answers that it exists.
    wrapped.after.set(once(Op::Create, "/log/", |key, inner| {
        Box::pin(async move {
            inner.delete(&Path::from(key.as_str())).await.unwrap();
            Some(already_exists(&key))
        })
    }));
    wrapped.take();
    assert_eq!(store.append_logs("Job", Some(&cursor("1:1")), &page(&["b"], "2:1")).await.unwrap(), 2);
    let creates = wrapped.take().into_iter().filter(|(op, key)| *op == Op::Create && key.contains("/log/")).count();
    assert_eq!(creates, 2, "the call ran again");
    assert_eq!(texts(&store, "Job", 0, 10).await, [(0, "a".to_owned()), (1, "b".to_owned())]);
}

#[tokio::test]
async fn a_page_gone_between_list_and_get_restarts_the_call() {
    let (wrapped, writer) = wrapped();
    writer.append_logs("Job", None, &page(&["a"], "1:1")).await.unwrap();
    writer.append_logs("Job", Some(&cursor("1:1")), &page(&["b"], "2:1")).await.unwrap();
    // A new value remembers no end, so its `log_end` lists and reads the last page.
    let store = ObjectOutputStore::new(Arc::clone(&wrapped) as Arc<dyn ObjectStore>, PREFIX);
    let gets = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&gets);
    // The first GET of the last page finds nothing, as a `remove` deleted it meanwhile.
    wrapped.before.set(Arc::new(move |op, key, _| {
        let first = op == Op::Get
            && key.ends_with("00000000000000000001.00000000000000000001")
            && seen.fetch_add(1, Ordering::SeqCst) == 0;
        Box::pin(async move { first.then(|| Error::NotFound { path: key, source: "gone".into() }) })
    }));
    assert_eq!(store.log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("2:1")), 2, 2));
    assert_eq!(gets.load(Ordering::SeqCst), 2, "the call ran again");
}

#[tokio::test]
async fn a_gap_in_the_pages_ends_read_logs() {
    let inner = memory();
    let store = ObjectOutputStore::new(Arc::clone(&inner), PREFIX);
    store.append_logs("Job", None, &page(&["a", "b"], "1:2")).await.unwrap();
    store.append_logs("Job", Some(&cursor("1:2")), &page(&["c"], "2:1")).await.unwrap();
    store.append_logs("Job", Some(&cursor("2:1")), &page(&["d"], "3:1")).await.unwrap();
    let id = String::from_utf8(get(&inner, &format!("{}/gen", root("Job"))).await).unwrap();
    let middle = format!("{}/{id}/log/{}/{}", root("Job"), part(0, 0), part(1, 2));
    inner.delete(&Path::from(middle)).await.unwrap();
    assert_eq!(texts(&store, "Job", 0, 10).await, [(0, "a".to_owned()), (1, "b".to_owned())]);
    assert_eq!(texts(&store, "Job", 3, 10).await, [(3, "d".to_owned())], "a read after the gap starts at its page");
}

// ---- Task 3: the files ----

/// Whether the folder of `root` keeps case: it writes `a` and looks for `A`.
fn case_insensitive(root: &std::path::Path) -> bool {
    std::fs::write(root.join("case-probe-a"), "").unwrap();
    let insensitive = root.join("CASE-PROBE-A").exists();
    std::fs::remove_file(root.join("case-probe-a")).unwrap();
    insensitive
}

#[tokio::test]
async fn names_and_paths_that_differ_by_case_stay_apart_on_the_local_file_system() {
    let (root, inner) = local();
    let insensitive = case_insensitive(root.path());
    println!("the temp folder is case-{}sensitive", if insensitive { "in" } else { "" });
    let store = ObjectOutputStore::new(inner, PREFIX);
    store.put_file("Job", &CopyFile::new("/out/A", "upper")).await.unwrap();
    store.put_file("Job", &CopyFile::new("/out/a", "lower")).await.unwrap();
    store.put_file("job", &CopyFile::new("/out/a", "other container")).await.unwrap();
    store.append_logs("Job", None, &page(&["Job"], "1:1")).await.unwrap();
    store.append_logs("job", None, &page(&["job"], "1:1")).await.unwrap();
    let read = |c: &'static str, p: &'static str| {
        let store = store.clone();
        async move { store.read_file(c, p).await.unwrap().unwrap().contents }
    };
    assert_eq!(read("Job", "/out/A").await, b"upper");
    assert_eq!(read("Job", "/out/a").await, b"lower");
    assert_eq!(read("job", "/out/a").await, b"other container");
    assert_eq!(store.files("Job").await.unwrap().len(), 2);
    assert_eq!(texts(&store, "job", 0, 10).await, [(0, "job".to_owned())]);
    assert_eq!(texts(&store, "Job", 0, 10).await, [(0, "Job".to_owned())]);
}

#[tokio::test]
async fn a_mode_and_long_paths_are_kept_on_the_local_file_system() {
    let (_root, inner) = local();
    let store = ObjectOutputStore::new(inner, PREFIX);
    let long = format!("/{}", "a".repeat(4999));
    let quoted = format!("/out/{}", "\"\\".repeat(1500)); // its JSON escapes take 6000 bytes
    let mut file = CopyFile::new(long.clone(), "contents");
    file.mode = 0o600;
    store.put_file("Job", &file).await.unwrap();
    store.put_file("Job", &CopyFile::new(quoted.clone(), "")).await.unwrap();
    store.put_file("Job", &CopyFile::new("/short", vec![b'\n'; 3])).await.unwrap();
    let mut expected = vec![
        StoredFile::new(long.clone(), 8, 0o600),
        StoredFile::new(quoted, 0, 0o644),
        StoredFile::new("/short", 3, 0o644),
    ];
    expected.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(store.files("Job").await.unwrap(), expected);
    let read = store.read_file("Job", &long).await.unwrap().unwrap();
    assert_eq!((read.path, read.contents, read.mode), (long, b"contents".to_vec(), 0o600));
    assert_eq!(store.read_file("Job", "/short").await.unwrap().unwrap().contents, b"\n\n\n");
}

#[tokio::test]
async fn a_file_without_a_header_line_is_damaged() {
    let inner = memory();
    let store = ObjectOutputStore::new(Arc::clone(&inner), PREFIX);
    store.put_file("Job", &CopyFile::new("/out/a", "x")).await.unwrap();
    let id = String::from_utf8(get(&inner, &format!("{}/gen", root("Job"))).await).unwrap();
    let key = Path::from(format!("{}/{id}/files/{}", root("Job"), hex(b"/out/a")));
    inner.put(&key, PutPayload::from_static(b"{\"path\":\"/out/a\"")).await.unwrap();
    for error in [store.files("Job").await.unwrap_err(), store.read_file("Job", "/out/a").await.unwrap_err()] {
        assert_eq!(error.kind, OutputErrorKind::Other);
        assert_eq!(error.message, "outputs of Job are damaged: a file has no header line");
    }
}

// ---- Task 4: remove ----

#[tokio::test]
async fn objects_of_a_dead_generation_are_ignored_and_deleted_by_the_next_remove() {
    let inner = memory();
    let store = ObjectOutputStore::new(Arc::clone(&inner), PREFIX);
    store.append_logs("Job", None, &page(&["live"], "1:1")).await.unwrap();
    // A late writer's page and file in a generation that a `remove` already switched away from.
    let dead = new_id();
    let page_key = format!("{}/{dead}/log/{}/{}", root("Job"), part(0, 0), part(0, 0));
    let object = serde_json::to_vec(&PageOut {
        call: &new_id(),
        next: &cursor("9:1"),
        bytes: 4,
        cut: false,
        lines: &[line("dead")],
    })
    .unwrap();
    inner.put(&Path::from(page_key), PutPayload::from(object)).await.unwrap();
    let file_key = format!("{}/{dead}/files/{}", root("Job"), hex(b"/out/a"));
    inner.put(&Path::from(file_key), PutPayload::from_static(b"{\"path\":\"/out/a\",\"mode\":420}\nx")).await.unwrap();

    assert_eq!(store.log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("1:1")), 1, 4));
    assert_eq!(store.files("Job").await.unwrap(), []);
    assert_eq!(store.read_file("Job", "/out/a").await.unwrap(), None);
    store.remove("Job").await.unwrap();
    assert_eq!(keys(&inner).await, Vec::<String>::new());
}

#[tokio::test]
async fn a_crash_after_the_generation_is_deleted_leaves_a_fresh_container() {
    let inner = memory();
    let store = ObjectOutputStore::new(Arc::clone(&inner), PREFIX);
    store.append_logs("Job", None, &page(&["a"], "1:1")).await.unwrap();
    store.put_file("Job", &CopyFile::new("/out/a", "x")).await.unwrap();
    inner.delete(&Path::from(format!("{}/gen", root("Job")))).await.unwrap(); // the remove stops here
    assert_eq!(store.log_end("Job").await.unwrap(), LogEnd::default());
    assert_eq!(store.files("Job").await.unwrap(), []);
    assert_eq!(texts(&store, "Job", 0, 10).await, []);
    assert_eq!(keys(&inner).await.len(), 2, "the old page and file are left");
    // A new write starts a new generation; the next remove deletes the old one too.
    assert_eq!(store.append_logs("Job", None, &page(&["fresh"], "5:1")).await.unwrap(), 1);
    store.remove("Job").await.unwrap();
    assert_eq!(keys(&inner).await, Vec::<String>::new());
}

#[tokio::test]
async fn the_cleanup_keeps_a_generation_started_after_the_switch() {
    let (wrapped, store) = wrapped();
    store.append_logs("Job", None, &page(&["old"], "1:1")).await.unwrap();
    // Between the remove's listing and its read of the generation, another node writes to a fresh container.
    wrapped.before.set(once(Op::Get, "/gen", |_, inner| {
        Box::pin(async move {
            ObjectOutputStore::new(inner, PREFIX).append_logs("Job", None, &page(&["new"], "1:1")).await.unwrap();
            None
        })
    }));
    store.remove("Job").await.unwrap();
    assert_eq!(texts(&store, "Job", 0, 10).await, [(0, "new".to_owned())]);
    assert_eq!(keys(&wrapped.inner).await.len(), 2, "the new generation and its page");
}

#[tokio::test]
async fn an_empty_block_folder_and_a_staged_file_on_disk_are_skipped() {
    let (root, inner) = local();
    ObjectOutputStore::new(Arc::clone(&inner), PREFIX).append_logs("Job", None, &page(&["a"], "1:1")).await.unwrap();
    let container = root.path().join(PREFIX).join("containers").join(stored_name("Job"));
    let id = std::fs::read_to_string(container.join("gen")).unwrap();
    let log = container.join(&id).join("log");
    // A crashed write of page 1 left its staged file; an empty folder sorts after the block.
    std::fs::write(log.join(part(0, 0)).join(format!("{}#1", part(1, 1))), "partial").unwrap();
    std::fs::create_dir(log.join(part(7, 9))).unwrap();
    let store = ObjectOutputStore::new(inner, PREFIX); // remembers no end: it lists
    assert_eq!(store.log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("1:1")), 1, 1));
    assert_eq!(store.append_logs("Job", Some(&cursor("1:1")), &page(&["b"], "2:1")).await.unwrap(), 2);
    assert_eq!(texts(&store, "Job", 0, 10).await, [(0, "a".to_owned()), (1, "b".to_owned())]);
    store.remove("Job").await.unwrap();
    assert_eq!(store.log_end("Job").await.unwrap(), LogEnd::default());
}

// ---- Task 5: conformance and cost ----

#[tokio::test]
async fn it_passes_the_check_twice_in_memory_under_a_prefix_beside_other_data() {
    let inner = memory();
    inner.put(&Path::from("elsewhere/kept"), PutPayload::from_static(b"x")).await.unwrap();
    let store = ObjectOutputStore::new(Arc::clone(&inner), PREFIX);
    store.put_file("other", &CopyFile::new("/kept", "x")).await.unwrap();
    check_output_store(&store).await;
    check_output_store(&store).await;
    assert_eq!(store.files("other").await.unwrap(), [StoredFile::new("/kept", 1, 0o644)]);
    assert_eq!(get(&inner, "elsewhere/kept").await, b"x");
    check_output_store(&ObjectOutputStore::new(memory(), Path::default())).await; // at the root
}

#[tokio::test]
async fn it_passes_the_check_on_the_local_file_system() {
    for (fsync, cleanup) in [(false, false), (true, true), (true, false), (false, true)] {
        let root = tempfile::tempdir().unwrap();
        let local =
            LocalFileSystem::new_with_prefix(root.path()).unwrap().with_fsync(fsync).with_automatic_cleanup(cleanup);
        check_output_store(&ObjectOutputStore::new(Arc::new(local), PREFIX)).await;
    }
}

#[tokio::test]
async fn each_call_makes_the_requests_of_the_table() {
    let (wrapped, store) = wrapped();
    assert_eq!((store.log_end("Job").await.unwrap(), wrapped.count()), (LogEnd::default(), 1), "log_end of nothing");
    store.append_logs("Job", None, &page(&["a"], "1:1")).await.unwrap();
    assert_eq!(wrapped.count(), 5, "the first append");
    store.append_logs("Job", Some(&cursor("1:1")), &page(&["b", "c"], "2:2")).await.unwrap();
    let ops: Vec<Op> = wrapped.take().into_iter().map(|(op, _)| op).collect();
    assert_eq!(ops, [Op::Get, Op::Create, Op::Get], "a remembered append: no list");
    store.log_end("Job").await.unwrap();
    let ops: Vec<Op> = wrapped.take().into_iter().map(|(op, _)| op).collect();
    assert_eq!(ops, [Op::Get, Op::Get], "a remembered log_end: the generation and a head of the next page");
    assert_eq!(store.read_logs("Job", 0, 10).await.unwrap().len(), 3);
    assert_eq!(wrapped.count(), 3 + 2, "read_logs of two pages");
    assert_eq!(store.read_logs("Job", 1, 1).await.unwrap().len(), 1);
    assert_eq!(wrapped.count(), 3 + 1, "read_logs of one page");
    store.read_logs("Job", 0, 0).await.unwrap();
    assert_eq!(wrapped.count(), 0, "read_logs with limit 0");

    // New values on the same store remember nothing: a cold `log_end`, and a cold append.
    let cold = || ObjectOutputStore::new(Arc::clone(&wrapped) as Arc<dyn ObjectStore>, PREFIX);
    assert_eq!(cold().log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("2:2")), 3, 3));
    assert_eq!(wrapped.count(), 4, "a cold log_end");
    assert_eq!(cold().append_logs("Job", Some(&cursor("2:2")), &page(&["d"], "3:1")).await.unwrap(), 4);
    assert_eq!(wrapped.count(), 6, "a cold append");
    let warmed = cold();
    warmed.log_end("Job").await.unwrap();
    wrapped.take();
    assert_eq!(warmed.append_logs("Job", Some(&cursor("3:1")), &page(&[], "4:0")).await.unwrap(), 4);
    assert_eq!(wrapped.count(), 3, "a cold log_end writes the end the next append uses; an empty page too");
    assert_eq!(warmed.append_logs("Job", Some(&cursor("4:0")), &page(&["e"], "5:1")).await.unwrap(), 5);
    assert_eq!(wrapped.count(), 3, "after an empty page");
    assert_eq!(store.log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("5:1")), 5, 5));
    assert_eq!(wrapped.count(), 2 + 3, "a remembered log_end that finds another value's page lists");
    assert_eq!(store.log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("5:1")), 5, 5));
    assert_eq!(wrapped.count(), 2, "and remembers the new end");
    let texts: Vec<String> = store.read_logs("Job", 0, 10).await.unwrap().into_iter().map(|s| s.line.text).collect();
    assert_eq!(texts, ["a", "b", "c", "d", "e"]);
    wrapped.take();

    store.put_file("Files", &CopyFile::new("/out/a", "x")).await.unwrap();
    assert_eq!(wrapped.count(), 3, "the first put_file");
    store.put_file("Files", &CopyFile::new("/out/b", "y")).await.unwrap();
    assert_eq!(wrapped.count(), 2, "put_file");
    assert_eq!(store.files("Files").await.unwrap().len(), 2);
    assert_eq!(wrapped.count(), 2 + 2, "files of two");
    store.read_file("Files", "/out/a").await.unwrap().unwrap();
    assert_eq!(wrapped.count(), 2, "read_file");
    store.remove("Files").await.unwrap();
    let ops: Vec<Op> = wrapped.take().into_iter().map(|(op, _)| op).collect();
    assert_eq!(ops, [Op::Delete, Op::List, Op::Get, Op::Delete, Op::Delete], "remove: 3 and the deletes");
    store.remove("Files").await.unwrap();
    assert_eq!(wrapped.count(), 2, "remove of nothing");

    let file = CopyFile::new("/out/a", "x");
    let bad_page = page(&["x"], "1:1");
    for name in ["../x", ""] {
        assert!(store.log_end(name).await.is_err());
        assert!(store.append_logs(name, None, &bad_page).await.is_err());
        assert!(store.read_logs(name, 0, 10).await.is_err());
        assert!(store.put_file(name, &file).await.is_err());
        assert!(store.files(name).await.is_err());
        assert!(store.read_file(name, "/out/a").await.is_err());
        assert!(store.remove(name).await.is_err());
    }
    assert!(store.put_file("Job", &CopyFile::new("../x", "x")).await.is_err());
    assert!(store.read_file("Job", "/out/../../x").await.is_err());
    assert_eq!(wrapped.count(), 0, "invalid input makes no request");
}

// ---- The remembered end ----

/// The kinds of the requests since the last call.
fn ops(wrapped: &Wrapped) -> Vec<Op> {
    wrapped.take().into_iter().map(|(op, _)| op).collect()
}

#[tokio::test]
async fn two_values_as_two_nodes_keep_each_line_once() {
    let (wrapped, a) = wrapped();
    let b = ObjectOutputStore::new(Arc::clone(&wrapped.inner), PREFIX);
    a.append_logs("Job", None, &page(&["a"], "1:1")).await.unwrap();
    b.append_logs("Job", Some(&cursor("1:1")), &page(&["b"], "2:1")).await.unwrap();
    let before = keys(&wrapped.inner).await;
    wrapped.take();
    // A remembers the end after its own page, which B's page follows now.
    let error = a.append_logs("Job", Some(&cursor("1:1")), &page(&["stale"], "9:1")).await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Conflict, "{error}");
    assert_eq!(ops(&wrapped), [Op::Get, Op::Create, Op::Get], "the generation, the create, the page found there");
    assert_eq!(keys(&wrapped.inner).await, before, "nothing stored");
    assert_eq!(a.log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("2:1")), 2, 2));
    assert_eq!(wrapped.count(), 4, "the collision dropped A's end");
    assert_eq!(a.log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("2:1")), 2, 2));
    assert_eq!(wrapped.count(), 2, "and the cold log_end remembered B's");

    // With no collision first, A's log_end finds B's page and lists.
    b.append_logs("Job", Some(&cursor("2:1")), &page(&["c"], "3:1")).await.unwrap();
    assert_eq!(a.log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("3:1")), 3, 3));
    assert_eq!(wrapped.count(), 5);
    assert_eq!(a.append_logs("Job", Some(&cursor("3:1")), &page(&["d"], "4:1")).await.unwrap(), 4);
    assert_eq!(wrapped.count(), 3);
    assert_eq!(b.log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("4:1")), 4, 4));
    assert_eq!(
        texts(&a, "Job", 0, 10).await,
        [(0, "a".to_owned()), (1, "b".to_owned()), (2, "c".to_owned()), (3, "d".to_owned())]
    );
}

#[tokio::test]
async fn a_remove_by_another_value_makes_a_remembered_append_a_conflict_that_writes_nothing() {
    let (wrapped, a) = wrapped();
    a.append_logs("Job", None, &page(&["a"], "1:1")).await.unwrap();
    ObjectOutputStore::new(Arc::clone(&wrapped.inner), PREFIX).remove("Job").await.unwrap();
    wrapped.take();
    let error = a.append_logs("Job", Some(&cursor("1:1")), &page(&["b"], "2:1")).await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Conflict, "{error}");
    assert_eq!(ops(&wrapped), [Op::Get], "the generation is gone: no write");
    assert_eq!(keys(&wrapped.inner).await, Vec::<String>::new());
    assert_eq!(a.log_end("Job").await.unwrap(), LogEnd::default());
    assert_eq!(wrapped.count(), 1);
    assert_eq!(a.append_logs("Job", None, &page(&["new"], "1:1")).await.unwrap(), 1);
    assert_eq!(wrapped.count(), 5, "a first append in a new generation");
}

#[tokio::test]
async fn a_generation_changed_during_a_remembered_append_lists_and_conflicts() {
    let (wrapped, store) = wrapped();
    store.append_logs("Job", None, &page(&["a"], "1:1")).await.unwrap();
    // Between the page's create and the second read of `gen`, another node removes the container and writes afresh.
    wrapped.after.set(once(Op::Create, "/log/", |_, inner| {
        Box::pin(async move {
            let other = ObjectOutputStore::new(inner, PREFIX);
            other.remove("Job").await.unwrap();
            other.append_logs("Job", None, &page(&["fresh"], "7:1")).await.unwrap();
            None
        })
    }));
    wrapped.take();
    let error = store.append_logs("Job", Some(&cursor("1:1")), &page(&["b"], "2:1")).await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Conflict, "{error}");
    assert_eq!(error.message, "logs of Job: the stored cursor is 7:1, not 1:1");
    let tries = [Op::Get, Op::Create, Op::Get, Op::Get, Op::List, Op::List, Op::Get];
    assert_eq!(ops(&wrapped), tries, "the remembered try, then a try that lists");
    assert_eq!(store.log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("7:1")), 1, 5));
    assert_eq!(wrapped.count(), 2, "a Conflict that a listing found keeps the end it found");
    assert_eq!(texts(&store, "Job", 0, 10).await, [(0, "fresh".to_owned())]);
}

#[tokio::test]
async fn an_error_drops_the_remembered_end() {
    let (wrapped, store) = wrapped();
    store.append_logs("Job", None, &page(&["a"], "1:1")).await.unwrap();
    let timed_out = |_, _| Box::pin(async { Some(generic(io::Error::from(io::ErrorKind::TimedOut))) }) as BoxFuture<_>;
    wrapped.before.set(once(Op::Get, "/log/", timed_out));
    assert_eq!(store.log_end("Job").await.unwrap_err().kind, OutputErrorKind::Unavailable);
    wrapped.take();
    assert_eq!(store.log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("1:1")), 1, 1));
    assert_eq!(wrapped.count(), 4, "cold");
}

#[tokio::test]
async fn more_containers_than_the_bound_drop_the_one_used_longest_ago() {
    let (wrapped, store) = wrapped();
    for i in 0..=REMEMBERED {
        store.append_logs(&format!("c{i}"), None, &page(&["x"], "1:1")).await.unwrap();
    }
    assert_eq!(store.ends().entries.len(), REMEMBERED);
    wrapped.take();
    store.append_logs("c0", Some(&cursor("1:1")), &page(&["y"], "2:1")).await.unwrap();
    assert_eq!(wrapped.count(), 6, "the first container is cold again");
    store.append_logs(&format!("c{REMEMBERED}"), Some(&cursor("1:1")), &page(&["y"], "2:1")).await.unwrap();
    assert_eq!(wrapped.count(), 3, "the last is remembered");
    assert_eq!(store.ends().entries.len(), REMEMBERED);
}

#[tokio::test]
async fn clones_share_the_remembered_ends() {
    let (wrapped, store) = wrapped();
    store.append_logs("Job", None, &page(&["a"], "1:1")).await.unwrap();
    wrapped.take();
    assert_eq!(store.clone().log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("1:1")), 1, 1));
    assert_eq!(wrapped.count(), 2);
}

/// Creates and starts the container `name` with the label of the archiver's prefix `ci-`.
async fn labelled(fake: &FakeRuntime, name: &str) {
    let mut spec = ContainerSpec::new(name, "alpine:3");
    spec.labels.insert(PREFIX_LABEL.into(), "ci-".into());
    fake.create(&spec).await.unwrap();
    fake.start(name).await.unwrap();
}

/// Adds lines `texts` to the log of `name`, stamped at the Unix second `second`.
fn push(fake: &FakeRuntime, name: &str, second: i64, texts: &[String]) {
    for text in texts {
        fake.push_log(name, LogLine::new(cicada::time::from_micros(second * 1_000_000), LogStream::Out, text));
    }
}

/// A running archiver of the prefix `ci-` into `store`; send to stop it, then await the handle.
fn archiver(fake: &FakeRuntime, store: &ObjectOutputStore) -> (tokio::sync::oneshot::Sender<()>, JoinHandle<()>) {
    let archiver =
        LogArchiver::new(Arc::new(fake.clone()), Arc::new(store.clone()), "ci-", ArchiveSettings::new()).unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let handle = tokio::spawn(archiver.run(async move {
        let _ = stopped.await;
    }));
    (stop, handle)
}

fn strings(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|t| (*t).to_owned()).collect()
}

/// Rounds run at 0 s, 2 s, 4 s and so on; the test looks at odd seconds.
#[tokio::test(start_paused = true)]
async fn archiver_rounds_cost_fewer_requests_with_a_remembered_end() {
    let fake = FakeRuntime::new();
    labelled(&fake, "ci-1").await;
    push(&fake, "ci-1", 100, &strings(&["a", "b"]));
    let (wrapped, store) = wrapped();
    let (stop, handle) = archiver(&fake, &store);
    sleep(SECOND).await;
    assert_eq!(wrapped.count(), 1 + 5 + 3, "nothing stored, then the start of the log and its first page");
    sleep(2 * SECOND).await;
    assert_eq!(ops(&wrapped), [Op::Get, Op::Get], "an idle round: no list");
    push(&fake, "ci-1", 101, &strings(&["c"]));
    sleep(2 * SECOND).await;
    assert_eq!(wrapped.count(), 2 + 3, "a round with new lines");
    stop.send(()).unwrap();
    handle.await.unwrap();

    // A new value, as after a restart of the node.
    push(&fake, "ci-1", 102, &strings(&["d"]));
    let restarted = ObjectOutputStore::new(Arc::clone(&wrapped) as Arc<dyn ObjectStore>, PREFIX);
    let (stop, handle) = archiver(&fake, &restarted);
    sleep(SECOND).await;
    assert_eq!(wrapped.count(), 4 + 3, "a cold round with one page: its log_end remembers the end");
    sleep(2 * SECOND).await;
    assert_eq!(wrapped.count(), 2, "then an idle round");
    stop.send(()).unwrap();
    handle.await.unwrap();
    let all = [(0, "a"), (1, "b"), (2, "c"), (3, "d")].map(|(n, t)| (n, t.to_owned()));
    assert_eq!(texts(&store, "ci-1", 0, 10).await, all);
}

#[tokio::test(start_paused = true)]
async fn two_archivers_with_two_values_store_every_line_once() {
    let fake = FakeRuntime::new();
    labelled(&fake, "ci-1").await;
    labelled(&fake, "ci-2").await;
    let inner = memory();
    let (one, two) = (ObjectOutputStore::new(Arc::clone(&inner), PREFIX), ObjectOutputStore::new(inner, PREFIX));
    let (stop_one, one_handle) = archiver(&fake, &one);
    let (stop_two, two_handle) = archiver(&fake, &two);
    let mut expected = Vec::new();
    for second in 0..10 {
        let texts: Vec<String> = (0..3).map(|i| format!("{second}-{i}")).collect();
        push(&fake, "ci-1", 100 + second, &texts);
        push(&fake, "ci-2", 100 + second, &texts);
        expected.extend(texts);
        sleep(2 * SECOND).await;
    }
    sleep(6 * SECOND).await;
    for name in ["ci-1", "ci-2"] {
        let stored: Vec<String> = texts(&one, name, 0, 1000).await.into_iter().map(|(_, t)| t).collect();
        assert_eq!(stored, expected, "{name}");
        assert_eq!(one.log_end(name).await.unwrap(), two.log_end(name).await.unwrap());
    }
    stop_one.send(()).unwrap();
    stop_two.send(()).unwrap();
    one_handle.await.unwrap();
    two_handle.await.unwrap();
}

// ---- expire ----

/// The prefix of the expire tests: not a word their messages hold.
const TENANT: &str = "tenant";

fn days(n: u32) -> NonZeroU32 {
    NonZeroU32::new(n).unwrap()
}

/// Sets the modification time of the file at `path`, or of every file under the folder at `path`, to `days` ago.
fn age(path: &std::path::Path, days: u64) {
    if path.is_dir() {
        for entry in std::fs::read_dir(path).unwrap() {
            age(&entry.unwrap().path(), days);
        }
    } else {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60)).unwrap();
    }
}

/// The folder of `container` on disk under [`TENANT`].
fn folder(root: &TempDir, container: &str) -> std::path::PathBuf {
    root.path().join(TENANT).join("containers").join(stored_name(container))
}

/// A store with a retention of 30 days under [`TENANT`] on a wrapped `LocalFileSystem`, and one without a retention.
fn expiring() -> (TempDir, Arc<Wrapped>, ObjectOutputStore, ObjectOutputStore) {
    let (root, inner) = local();
    let wrapped = Wrapped::new(inner);
    let plain = ObjectOutputStore::new(Arc::clone(&wrapped) as Arc<dyn ObjectStore>, TENANT);
    let store = plain.clone().with_retention_days(days(30));
    (root, wrapped, store, plain)
}

/// Stores a page and a file of `container`.
async fn fill(store: &ObjectOutputStore, container: &str) {
    store.append_logs(container, None, &page(&["x"], "1:1")).await.unwrap();
    store.put_file(container, &CopyFile::new("/out/a", "x")).await.unwrap();
}

/// The keys of the object store under the root of `container`.
async fn keys_of(store: &Arc<dyn ObjectStore>, container: &str) -> Vec<String> {
    let safe = stored_name(container);
    keys(store).await.into_iter().filter(|key| key.contains(&format!("/{safe}/"))).collect()
}

#[tokio::test]
async fn expire_removes_containers_past_the_retention() {
    let (root, wrapped, store, plain) = expiring();
    assert_eq!(store.expire().await.unwrap(), 0, "nothing under containers/");
    for name in ["Old", "Fresh"] {
        fill(&store, name).await;
    }
    age(&folder(&root, "Old"), 31);
    age(&folder(&root, "Fresh"), 29);
    wrapped.take();
    assert_eq!(plain.expire().await.unwrap(), 0, "no retention removes nothing");
    assert_eq!(wrapped.count(), 0, "and makes no request");
    assert!(store.ends().entries.keys().any(|root| root.contains(&stored_name("Old"))), "the store remembers Old");
    let spared = stored_name("Old");
    assert_eq!(store.expire_except(|name| name == spared).await.unwrap(), 0, "a container that is spared stays");
    assert_eq!(ops(&wrapped), [Op::List]);

    wrapped.take();
    assert_eq!(store.expire().await.unwrap(), 1);
    let one_list_then_a_remove = [Op::List, Op::List, Op::Delete, Op::List, Op::Get, Op::Delete, Op::Delete];
    assert_eq!(ops(&wrapped), one_list_then_a_remove, "the containers, Old again, its remove and its 2 objects");
    assert_eq!(keys_of(&wrapped.inner, "Old").await, Vec::<String>::new());
    assert!(!store.ends().entries.keys().any(|root| root.contains(&stored_name("Old"))), "its end is forgotten");
    assert_eq!(keys_of(&wrapped.inner, "Fresh").await.len(), 3, "gen, a page and a file");
    assert_eq!(store.log_end("Fresh").await.unwrap(), LogEnd::new(Some(cursor("1:1")), 1, 1));
    assert_eq!(store.log_end("Old").await.unwrap(), LogEnd::default());
}

#[tokio::test]
async fn expire_keeps_a_long_live_log() {
    let (root, wrapped, store, _) = expiring();
    store.append_logs("Job", None, &page(&["a"], "1:1")).await.unwrap();
    store.append_logs("Job", Some(&cursor("1:1")), &page(&["b"], "2:1")).await.unwrap();
    age(&folder(&root, "Job"), 40);
    let id = std::fs::read_to_string(folder(&root, "Job").join("gen")).unwrap();
    age(&folder(&root, "Job").join(&id).join("log").join(part(0, 0)).join(part(1, 1)), 1);
    assert_eq!(store.expire().await.unwrap(), 0);
    assert_eq!(keys_of(&wrapped.inner, "Job").await.len(), 3);
}

#[tokio::test]
async fn expire_removes_a_container_of_dead_objects_and_leaves_what_is_not_a_container() {
    let (root, wrapped, store, _) = expiring();
    let inner = Arc::clone(&wrapped.inner);
    let dead = format!("{TENANT}/containers/{}/{}", stored_name("Dead"), new_id());
    let others = [
        format!("{TENANT}/containers/notes/kept"),
        format!("{TENANT}/containers/stray-0123456789abcdef"),
        format!("{TENANT}/probes/{}", new_id()),
        "elsewhere/kept".to_owned(),
        format!("{TENANT}-other/containers/{}/gen", stored_name("Job")),
    ];
    let page_key = format!("{dead}/log/{}/{}", part(0, 0), part(0, 0));
    for key in others.iter().chain([&page_key, &format!("{dead}/files/{}", hex(b"/out/a"))]) {
        inner.put(&Path::from(key.as_str()), PutPayload::from_static(b"x")).await.unwrap();
    }
    age(root.path(), 40);
    assert_eq!(store.expire().await.unwrap(), 1, "the container without a generation");
    assert_eq!(keys_of(&inner, "Dead").await, Vec::<String>::new());
    let kept = [
        "elsewhere/kept".to_owned(),
        format!("{TENANT}-other/containers/{}/gen", stored_name("Job")),
        format!("{TENANT}/containers/notes/kept"),
        format!("{TENANT}/containers/stray-0123456789abcdef"),
        format!("{TENANT}/probes/<gen>"), // `keys` writes every id so
    ];
    assert_eq!(keys(&inner).await, kept);
}

#[tokio::test]
async fn expire_keeps_a_container_written_before_its_second_look_and_skips_one_removed() {
    let (root, wrapped, store, _) = expiring();
    fill(&store, "Written").await;
    fill(&store, "Removed").await;
    age(root.path(), 31);
    let written: &'static str = stored_name("Written").leak();
    let removed: &'static str = stored_name("Removed").leak();
    let hooks = [
        once(Op::List, written, |_, inner| {
            Box::pin(async move {
                let other = ObjectOutputStore::new(inner, TENANT);
                other.put_file("Written", &CopyFile::new("/out/b", "late")).await.unwrap();
                None
            })
        }),
        once(Op::List, removed, |_, inner| {
            Box::pin(async move {
                ObjectOutputStore::new(inner, TENANT).remove("Removed").await.unwrap();
                None
            })
        }),
    ];
    wrapped.before.set(Arc::new(move |op, key, inner| {
        let (first, second) = (hooks[0](op, key.clone(), Arc::clone(&inner)), hooks[1](op, key, inner));
        Box::pin(async move { first.await.or(second.await) })
    }));
    assert_eq!(store.expire().await.unwrap(), 0, "one written, one removed by another node: neither counts");
    assert_eq!(store.files("Written").await.unwrap().len(), 2);
    assert_eq!(keys_of(&wrapped.inner, "Removed").await, Vec::<String>::new());
}

#[tokio::test]
async fn a_failed_removal_lets_expire_remove_the_rest_and_names_no_key() {
    let (root, wrapped, store, _) = expiring();
    fill(&store, "Denied").await;
    fill(&store, "Gone").await;
    age(root.path(), 31);
    let denied: &'static str = stored_name("Denied").leak();
    let host = root.path().to_string_lossy().into_owned();
    wrapped.before.set(Arc::new(move |op, key, _| {
        let refuse = op == Op::Delete && key.contains(denied);
        let path = format!("{host}/{key}");
        Box::pin(async move { refuse.then(|| Error::PermissionDenied { path: path.clone(), source: path.into() }) })
    }));
    let error = store.expire().await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Other);
    assert_eq!(error.message, format!("expire: outputs of {denied}: deleting the generation: permission denied"));
    assert_eq!(keys_of(&wrapped.inner, "Gone").await, Vec::<String>::new(), "the other old container went");
    assert_eq!(keys_of(&wrapped.inner, "Denied").await.len(), 3);

    let host = root.path().to_string_lossy().into_owned();
    wrapped.before.set(once(Op::List, "containers", move |key, _| {
        let path = format!("{host}/{key}");
        Box::pin(async move { Some(Error::PermissionDenied { path: path.clone(), source: path.into() }) })
    }));
    let listing = store.expire().await.unwrap_err();
    assert_eq!(listing.message, "expire: listing the containers: permission denied");
    for message in [error.message, listing.message] {
        assert!(!message.contains(TENANT), "{message}");
        assert!(!message.contains("containers/"), "{message}");
        assert!(!message.contains(root.path().to_string_lossy().as_ref()), "{message}");
    }
}

// ---- Review round 1 ----

#[tokio::test]
async fn a_header_replaced_between_its_reads_restarts_the_call() {
    let (wrapped, store) = wrapped();
    let long = format!("/{}", "a".repeat(5000)); // a header over 4 KiB: two ranged reads
    let mut first = CopyFile::new(long.clone(), "one");
    first.mode = 0o600;
    store.put_file("Job", &first).await.unwrap();
    // A `put_file` of the same path with another mode lands between the header's first and second read.
    let replaced = store.clone();
    let path = long.clone();
    wrapped.after.set(once(Op::Get, "/files/", move |_, _| {
        let (store, path) = (replaced.clone(), path.clone());
        Box::pin(async move {
            let mut second = CopyFile::new(path, "second");
            second.mode = 0o755;
            store.put_file("Job", &second).await.unwrap();
            None
        })
    }));
    wrapped.take();
    assert_eq!(store.files("Job").await.unwrap(), [StoredFile::new(long, 6, 0o755)], "the new version, whole");
    let reads = wrapped.take().into_iter().filter(|(op, key)| *op == Op::Get && key.contains("/files/")).count();
    assert_eq!(reads, 2 + 2, "the second read failed its precondition, and the call ran again");
}

#[tokio::test]
async fn a_first_writer_that_loses_the_race_for_the_generation_takes_the_winners() {
    let (wrapped, store) = wrapped();
    let winner = new_id();
    let gen_key = format!("{}/gen", root("Job"));
    let id = winner.clone();
    // Another node creates `gen` just before this store's own create.
    wrapped.before.set(once(Op::Create, "/gen", move |key, inner| {
        let id = id.clone();
        Box::pin(async move {
            inner.put_opts(&Path::from(key.as_str()), PutPayload::from(id), PutMode::Create.into()).await.unwrap();
            None
        })
    }));
    assert_eq!(store.append_logs("Job", None, &page(&["x"], "1:1")).await.unwrap(), 1);
    assert_eq!(String::from_utf8(get(&wrapped.inner, &gen_key).await).unwrap(), winner);
    let keys = keys(&wrapped.inner).await;
    assert_eq!(keys.len(), 2, "one generation, the winner's, and its page: {keys:?}");
}

#[tokio::test]
async fn a_generation_gone_after_already_exists_restarts_the_call() {
    let (wrapped, store) = wrapped();
    // The create answers that `gen` exists, but a `remove` deleted it before the GET that follows.
    wrapped.before.set(once(Op::Create, "/gen", |key, _| Box::pin(async move { Some(already_exists(&key)) })));
    assert_eq!(store.append_logs("Job", None, &page(&["x"], "1:1")).await.unwrap(), 1);
    let gen_creates = wrapped.take().into_iter().filter(|(op, key)| *op == Op::Create && key.ends_with("/gen")).count();
    assert_eq!(gen_creates, 2, "the call ran again and started the generation");
    assert_eq!(store.log_end("Job").await.unwrap(), LogEnd::new(Some(cursor("1:1")), 1, 1));
}

// ---- check_create_only ----

/// The requests since the last call, which must all be on one probe under `probes/`.
fn probe_requests(wrapped: &Wrapped) -> Vec<Op> {
    let requests = wrapped.take();
    assert!(requests.iter().all(|(_, key)| key.starts_with(&format!("{PREFIX}/probes/"))), "{requests:?}");
    let keys: std::collections::BTreeSet<&String> = requests.iter().map(|(_, key)| key).collect();
    assert_eq!(keys.len(), 1, "one probe: {requests:?}");
    let probe = keys.into_iter().next().unwrap().rsplit('/').next().unwrap();
    assert!(is_id(probe), "{probe}");
    requests.into_iter().map(|(op, _)| op).collect()
}

#[tokio::test]
async fn check_create_only_passes_in_memory_and_leaves_nothing() {
    let (wrapped, store) = wrapped();
    store.check_create_only().await.unwrap();
    assert_eq!(probe_requests(&wrapped), [Op::Create, Op::Create, Op::Delete], "3 requests");
    assert_eq!(keys(&wrapped.inner).await, Vec::<String>::new());
    store.check_create_only().await.unwrap();
    assert_eq!(keys(&wrapped.inner).await, Vec::<String>::new(), "it runs again");
}

#[tokio::test]
async fn check_create_only_finds_a_create_that_overwrites_and_deletes_the_probe() {
    let (wrapped, store) = wrapped();
    // A store that ignores the condition: each create replaces what is there.
    wrapped.before.set(Arc::new(|op, key, inner| {
        Box::pin(async move {
            if op == Op::Create {
                inner.delete(&Path::from(key)).await.unwrap();
            }
            None
        })
    }));
    let error = store.check_create_only().await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Other);
    assert_eq!(
        error.message,
        "the create-only check of the object store: the object store overwrote an object on a create-only write \
         (PutMode::Create)"
    );
    assert_eq!(probe_requests(&wrapped), [Op::Create, Op::Create, Op::Delete]);
    assert_eq!(keys(&wrapped.inner).await, Vec::<String>::new(), "the probe is deleted");
}

#[tokio::test]
async fn check_create_only_deletes_the_probe_when_the_second_create_fails() {
    let (wrapped, store) = wrapped();
    let creates = AtomicUsize::new(0);
    wrapped.before.set(Arc::new(move |op, _, _| {
        let second = op == Op::Create && creates.fetch_add(1, Ordering::SeqCst) == 1;
        Box::pin(async move { second.then(|| generic(io::Error::from(io::ErrorKind::TimedOut))) })
    }));
    let error = store.check_create_only().await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Unavailable);
    assert_eq!(
        error.message,
        "the create-only check of the object store: creating the probe again: the object store is unavailable: timed out"
    );
    assert_eq!(probe_requests(&wrapped), [Op::Create, Op::Create, Op::Delete]);
    assert_eq!(keys(&wrapped.inner).await, Vec::<String>::new(), "the probe is deleted");
}

#[tokio::test]
async fn check_create_only_gives_the_error_of_a_failed_delete() {
    let (wrapped, store) = wrapped();
    wrapped.before.set(Arc::new(|op, key, _| {
        Box::pin(async move { (op == Op::Delete).then(|| Error::PermissionDenied { path: key, source: "no".into() }) })
    }));
    let error = store.check_create_only().await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Other);
    assert_eq!(error.message, "the create-only check of the object store: deleting the probe: permission denied");
    assert_eq!(keys(&wrapped.inner).await.len(), 1, "the probe stays");
}

#[tokio::test]
async fn check_create_only_on_a_store_without_create_only_writes_is_other() {
    let (wrapped, store) = wrapped();
    wrapped.before.set(Arc::new(|op, _, _| {
        Box::pin(async move {
            (op == Op::Create).then(|| Error::NotImplemented { operation: "put".into(), implementer: "Http".into() })
        })
    }));
    let error = store.check_create_only().await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Other);
    assert!(
        error
            .message
            .ends_with("creating a probe: the object store does not support create-only writes (PutMode::Create)"),
        "{error}"
    );
    assert_eq!(probe_requests(&wrapped), [Op::Create], "nothing to delete");
}

// ---- S3 and Azure: the cloud errors ----

#[cfg(any(feature = "objects-aws", feature = "objects-azure"))]
mod cloud {
    use object_store::RetryConfig;
    use object_store::client::{HttpError, HttpErrorKind};

    use super::*;

    /// A local port where nothing listens: one the system gave, then freed.
    fn closed_port() -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    }

    fn no_retries() -> RetryConfig {
        RetryConfig { max_retries: 0, ..RetryConfig::default() }
    }

    /// An error over an `HttpError`, as object_store's private `RetryError` is.
    #[derive(Debug, thiserror::Error)]
    #[error("request failed")]
    struct Retry(#[source] HttpError);

    #[test]
    fn an_http_error_maps_by_its_kind() {
        let c = Keys { name: "Job", root: Path::from("outputs/containers/job") };
        let http = |kind| generic(Retry(HttpError::new(kind, std::fmt::Error)));
        for kind in [HttpErrorKind::Connect, HttpErrorKind::Request, HttpErrorKind::Timeout, HttpErrorKind::Interrupted]
        {
            let mapped = c.failed("reading", Call::Get, http(kind));
            assert_eq!(mapped.kind, OutputErrorKind::Unavailable, "{kind:?}");
            assert!(
                mapped.message.starts_with("outputs of Job: reading: the object store is unavailable: "),
                "{mapped}"
            );
        }
        for kind in [HttpErrorKind::Decode, HttpErrorKind::Unknown] {
            assert_eq!(c.failed("reading", Call::Get, http(kind)).kind, OutputErrorKind::Other, "{kind:?}");
        }
        let decode_over_timeout =
            generic(HttpError::new(HttpErrorKind::Decode, io::Error::from(io::ErrorKind::TimedOut)));
        let mapped = c.failed("reading", Call::Get, decode_over_timeout);
        assert_eq!(mapped.kind, OutputErrorKind::Unavailable, "either rule is enough");
        for status in [
            Error::PermissionDenied { path: "k".into(), source: "403".into() },
            Error::Unauthenticated { path: "k".into(), source: "401".into() },
        ] {
            assert_eq!(c.failed("reading", Call::Get, status).kind, OutputErrorKind::Other);
        }
    }

    #[cfg(feature = "objects-aws")]
    fn s3(port: u16) -> object_store::aws::AmazonS3Builder {
        object_store::aws::AmazonS3Builder::new()
            .with_endpoint(format!("http://127.0.0.1:{port}"))
            .with_bucket_name("outputs")
            .with_region("us-east-1")
            .with_access_key_id("cicada-test")
            .with_secret_access_key("not-a-secret")
            .with_allow_http(true)
            .with_retry(no_retries())
    }

    #[cfg(feature = "objects-aws")]
    #[tokio::test]
    async fn no_server_behind_an_s3_store_is_unavailable() {
        let store = ObjectOutputStore::new(Arc::new(s3(closed_port()).build().unwrap()), PREFIX);
        let error = store.log_end("Job").await.unwrap_err();
        assert_eq!(error.kind, OutputErrorKind::Unavailable, "{error}");
    }

    #[cfg(feature = "objects-azure")]
    #[tokio::test]
    async fn no_server_behind_an_azure_store_is_unavailable() {
        let port = closed_port();
        let azure = object_store::azure::MicrosoftAzureBuilder::new()
            .with_account("cicadatest")
            .with_access_key("bm90LWEta2V5")
            .with_container_name("outputs")
            .with_endpoint(format!("http://127.0.0.1:{port}/cicadatest"))
            .with_allow_http(true)
            .with_retry(no_retries())
            .build()
            .unwrap();
        let store = ObjectOutputStore::new(Arc::new(azure), PREFIX);
        let error = store.log_end("Job").await.unwrap_err();
        assert_eq!(error.kind, OutputErrorKind::Unavailable, "{error}");
    }

    /// S3 with conditional writes disabled refuses `Create` before any request. The reads find nothing here, as on a
    /// fresh bucket, so the first create-only write is the call that fails.
    #[cfg(feature = "objects-aws")]
    #[tokio::test]
    async fn s3_without_conditional_writes_fails_with_other_before_any_request() {
        let disabled = s3(closed_port()).with_conditional_put(object_store::aws::S3ConditionalPut::Disabled);
        let wrapped = Wrapped::new(Arc::new(disabled.build().unwrap()));
        wrapped.before.set(Arc::new(|op, key, _| {
            Box::pin(async move { (op == Op::Get).then(|| Error::NotFound { path: key, source: "none".into() }) })
        }));
        let store = ObjectOutputStore::new(Arc::clone(&wrapped) as Arc<dyn ObjectStore>, PREFIX);
        let error = store.append_logs("Job", None, &page(&["x"], "1:1")).await.unwrap_err();
        assert_eq!(error.kind, OutputErrorKind::Other, "{error}");
        assert!(error.message.contains("create-only writes (PutMode::Create)"), "{error}");
        assert_eq!(wrapped.take().iter().map(|(op, _)| *op).collect::<Vec<_>>(), [Op::Get, Op::Create]);

        let error = store.check_create_only().await.unwrap_err();
        assert_eq!(error.kind, OutputErrorKind::Other, "{error}");
        assert!(error.message.contains("create-only writes (PutMode::Create)"), "{error}");
        assert_eq!(wrapped.take().iter().map(|(op, _)| *op).collect::<Vec<_>>(), [Op::Create]);
    }
}
