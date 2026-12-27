//! The stored files of a container job over HTTP (ADR 0141): their list, and each as a download that a browser saves
//! and never opens, read part by part from a folder and from an object store.
#![cfg(feature = "http")]

use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode, header};
use cicada::CreateOptions;
use cicada::address::percent;
use cicada::prelude::*;
use cicada_containers::object_store::local::LocalFileSystem;
use cicada_containers::object_store::memory::InMemory;
use cicada_containers::{
    Container, ContainerActor, ContainerJob, ContainerMsg, ContainerRoutes, ContainerRuntime, ContainerSettings,
    ContainerSpec, ContainerState, ContainerStatus, CopyFile, FakeRuntime, FolderOutputStore, LogCursor, LogEnd,
    LogLine, LogPage, LogStream, MemoryOutputStore, ObjectOutputStore, OpenFile, OutputError, OutputErrorKind,
    OutputStore, Outputs, StoredFile, StoredLine,
};
use cicada_test::TestActors;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tower::ServiceExt;

const SECOND: Duration = Duration::from_secs(1);
/// The files of the job `a`.
const FILES: &str = "/containers/ci.build/a/files";

/// A job that leaves what is in `/out`.
struct Build;

impl ContainerJob for Build {
    const TYPE: &'static str = "ci.build";
    type Request = Value;

    fn spec(&self, name: &str, _: &Value) -> Result<ContainerSpec, String> {
        Ok(ContainerSpec::new(name, "alpine:3"))
    }

    fn outputs(&self, _: &Value) -> Option<Outputs> {
        Some(Outputs::new("/out"))
    }
}

/// Where the ends go; no actor hosts it, so an end is `undelivered`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Nobody;

impl ActorRef for Nobody {
    const TYPE: &'static str = "test.nobody";
    type Message = Value;
}

fn settings() -> ContainerSettings {
    ContainerSettings::new("build-").unwrap()
}

/// A node that hosts `ci.build` with `store`, whose job `a` runs in `build-a`, and its routes.
struct Node {
    test: TestActors,
    routes: Router,
    fake: FakeRuntime,
}

impl Node {
    async fn running(store: Option<Arc<dyn OutputStore>>) -> Self {
        let fake = FakeRuntime::new();
        let builds = ContainerActor::new(Build, Arc::new(fake.clone()), settings());
        let builds = store.into_iter().fold(builds, ContainerActor::with_store);
        let routes = ContainerRoutes::new(fake.clone()).actor(&builds);
        let test = TestActors::builder().with(|node| node.host(builds)).build().await.unwrap();
        let state = serde_json::to_value(ContainerState::new(json!({}))).unwrap();
        let _ = test.system().create_actor_with(&Self::job(), state, CreateOptions::new()).await.unwrap();
        test.send(&Container::<Build>::named("a"), ContainerMsg::start(&Nobody, "Ended").unwrap()).await;
        test.run_until_idle().await;
        assert_eq!(fake.inspect("build-a").await.unwrap(), ContainerStatus::Running);
        let routes = routes.build(test.system().clone()).into();
        Self { test, routes, fake }
    }

    fn job() -> ActorAddress {
        Container::<Build>::named("a").address().unwrap()
    }

    /// The routes of another node, which reads `store`.
    fn elsewhere(&self, store: Option<Arc<dyn OutputStore>>) -> Router {
        let routes = ContainerRoutes::new(FakeRuntime::new()).job::<Build>(&settings());
        store.into_iter().fold(routes, ContainerRoutes::outputs).build(self.test.system().clone()).into()
    }

    /// Ends the container, and gives the actor the time to keep its files and remove it.
    async fn exit(&self) {
        self.fake.exit_with("build-a", ContainerStatus::Exited { code: 0 });
        self.test.advance_time_by(5 * SECOND).await;
        assert_eq!(self.fake.inspect("build-a").await.unwrap(), ContainerStatus::Missing);
    }
}

fn file(path: &str, contents: impl Into<Vec<u8>>, mode: u32) -> CopyFile {
    let mut file = CopyFile::new(path, contents);
    file.mode = mode;
    file
}

async fn ask(routes: &Router, path: &str) -> (StatusCode, HeaderMap, Body) {
    let response = routes.clone().oneshot(Request::get(path).body(Body::empty()).unwrap()).await.unwrap();
    let (parts, body) = response.into_parts();
    (parts.status, parts.headers, body)
}

async fn get(routes: &Router, path: &str) -> (StatusCode, Value) {
    let (status, _, body) = ask(routes, path).await;
    (status, serde_json::from_slice(&to_bytes(body, usize::MAX).await.unwrap()).unwrap())
}

/// The path of the download of `path`.
fn content(path: &str) -> String {
    format!("{FILES}/content?path={}", percent::encode(path))
}

/// The headers and the contents of the download of `path`.
async fn download(routes: &Router, path: &str) -> (HeaderMap, Vec<u8>) {
    let (status, headers, body) = ask(routes, &content(path)).await;
    assert_eq!(status, StatusCode::OK, "{path}");
    let contents = to_bytes(body, usize::MAX).await.unwrap().to_vec();
    assert_eq!(headers[header::CONTENT_LENGTH], contents.len().to_string(), "{path}");
    (headers, contents)
}

async fn refused(routes: &Router, path: &str, status: StatusCode, kind: &str) {
    let (answered, problem) = get(routes, path).await;
    assert_eq!(
        (answered, &problem["type"]),
        (status, &json!(format!("urn:cicada:problem:{kind}"))),
        "{path}: {problem}"
    );
}

#[tokio::test(start_paused = true)]
async fn the_files_of_a_job_are_there_at_its_end() {
    let store = MemoryOutputStore::new();
    let node = Node::running(Some(Arc::new(store.clone()))).await;
    node.fake.put_file("build-a", file("/out/report.txt", "all well", 0o644));
    node.fake.put_file("build-a", file("/out/bin/app", [0, 255], 0o755));
    let (status, before) = get(&node.routes, FILES).await;
    assert_eq!((status, before), (StatusCode::OK, json!({"items": [], "complete": false, "stored": true})));
    refused(&node.routes, &content("/out/report.txt"), StatusCode::NOT_FOUND, "no-such-file").await;

    node.exit().await;
    let items = json!([
        {"path": "/out/bin/app", "size": 2, "mode": 0o755},
        {"path": "/out/report.txt", "size": 8, "mode": 0o644},
    ]);
    let elsewhere = node.elsewhere(Some(Arc::new(store)));
    for routes in [&node.routes, &elsewhere] {
        let (_, list) = get(routes, FILES).await;
        assert_eq!(list, json!({"items": items, "complete": true, "stored": true}));
        assert_eq!(download(routes, "/out/report.txt").await.1, b"all well");
        assert_eq!(download(routes, "//out/./bin/app").await.1, [0, 255], "the cleaned path");
        refused(routes, &content("/out"), StatusCode::NOT_FOUND, "no-such-file").await;
        refused(routes, &content("/out/none"), StatusCode::NOT_FOUND, "no-such-file").await;
    }
    // The end says that the files were kept, and this node has no store to read them from.
    let (_, list) = get(&node.elsewhere(None), FILES).await;
    assert_eq!(list, json!({"items": [], "complete": true, "stored": true}));
    refused(&node.elsewhere(None), &content("/out/report.txt"), StatusCode::NOT_FOUND, "no-such-file").await;
}

#[tokio::test(start_paused = true)]
async fn a_job_without_a_store_kept_nothing() {
    let node = Node::running(None).await;
    node.fake.put_file("build-a", file("/out/report.txt", "all well", 0o644));
    for complete in [false, true] {
        let (_, list) = get(&node.routes, FILES).await;
        assert_eq!(list, json!({"items": [], "complete": complete, "stored": false}));
        if !complete {
            node.exit().await;
        }
    }
}

/// What the end says of the outputs, on a node that does not have the store: files are kept when the collection went
/// through, and also when it failed after some of them.
#[tokio::test(start_paused = true)]
async fn the_end_says_whether_files_are_kept() {
    let node = Node::running(None).await;
    let routes = node.elsewhere(None);
    let cases = [
        ("none", Value::Null, false),
        ("whole", json!({"stored": 5, "bytes": 9, "skipped": 0, "firstSkipped": []}), true),
        ("empty", json!({"stored": 0, "bytes": 0, "skipped": 0, "firstSkipped": []}), true),
        ("part", json!({"stored": 5, "bytes": 9, "skipped": 0, "firstSkipped": [], "error": "it failed"}), true),
        ("failed", json!({"stored": 0, "bytes": 0, "skipped": 0, "firstSkipped": [], "error": "it failed"}), false),
    ];
    for (key, outputs, stored) in cases {
        let end =
            json!({"outcome": "exited", "code": 0, "reason": "exited with code 0", "logs": "", "outputs": outputs});
        let state = json!({"request": {}, "goal": "run", "phase": "ended", "end": end});
        let job = Container::<Build>::named(key).address().unwrap();
        let _ = node.test.system().create_actor_with(&job, state, CreateOptions::new()).await.unwrap();
        let (_, list) = get(&routes, &FILES.replace("/a/", &format!("/{key}/"))).await;
        assert_eq!(list, json!({"items": [], "complete": true, "stored": stored}), "{key}");
    }
}

/// A store that fails half way through the files, until the actor gives up: the end counts those that it has, so a node
/// without the store knows of them too. When the store does not say what it has, the end goes out all the same.
#[tokio::test(start_paused = true)]
async fn files_that_were_stored_before_the_store_failed_are_kept() {
    for (does, stored) in [(Does::Refuse, 1), (Does::RefuseAndHang, 0)] {
        let store = MemoryOutputStore::new();
        let node = Node::running(Some(Arc::new(Hosts(store.clone(), does)))).await;
        node.fake.put_file("build-a", file("/out/a.txt", "all well", 0o644));
        node.fake.put_file("build-a", file("/out/b.txt", "never", 0o644));
        node.fake.exit_with("build-a", ContainerStatus::Exited { code: 0 });
        node.test.advance_time_by(3600 * SECOND).await;
        let (_, job) = get(&node.routes, "/containers/ci.build/a").await;
        let outputs = &job["end"]["outputs"];
        assert_eq!((&job["status"], &outputs["stored"]), (&json!("succeeded"), &json!(stored)), "{job}");
        assert_eq!(outputs["bytes"], 8 * stored, "{job}");
        assert!(outputs["error"].as_str().unwrap().contains("the store is down"), "{job}");

        let (_, list) = get(&node.elsewhere(None), FILES).await;
        assert_eq!(list, json!({"items": [], "complete": true, "stored": stored > 0}));
        let (_, list) = get(&node.elsewhere(Some(Arc::new(store))), FILES).await;
        assert_eq!((&list["items"][0]["path"], &list["stored"]), (&json!("/out/a.txt"), &json!(true)));
    }
}

/// A container that is gone before its end was seen left nothing, but for what a store had of it before.
#[tokio::test(start_paused = true)]
async fn a_container_that_went_missing_left_no_files() {
    let store = MemoryOutputStore::new();
    let node = Node::running(Some(Arc::new(store.clone()))).await;
    node.fake.put_file("build-a", file("/out/report.txt", "all well", 0o644));
    node.fake.remove("build-a").await.unwrap();
    node.test.advance_time_by(5 * SECOND).await;
    let (_, job) = get(&node.routes, "/containers/ci.build/a").await;
    assert_eq!(job["end"]["kind"], "missing", "{job}");
    assert_eq!(get(&node.routes, FILES).await.1, json!({"items": [], "complete": true, "stored": false}));
    refused(&node.routes, &content("/out/report.txt"), StatusCode::NOT_FOUND, "no-such-file").await;
    store.put_file("build-a", &file("/out/early.txt", "x", 0o644)).await.unwrap();
    let (_, list) = get(&node.routes, FILES).await;
    assert_eq!((&list["stored"], &list["items"][0]["path"]), (&json!(true), &json!("/out/early.txt")));
}

/// The container chooses the names, and a browser on the node's address must run none of it.
#[tokio::test(start_paused = true)]
async fn a_download_is_saved_under_its_name_and_never_opened() {
    let store = MemoryOutputStore::new();
    let node = Node::running(Some(Arc::new(store.clone()))).await;
    let (text, bytes) = ("text/plain; charset=utf-8", "application/octet-stream");
    let cases = [
        ("/out/a\";x=.txt", text, "a__x_.txt", "a%22%3Bx%3D.txt"),
        ("/out/a;filename=b.html", bytes, "a_filename_b.html", "a%3Bfilename%3Db.html"),
        ("/out/résumé.pdf", bytes, "r_sum_.pdf", "r%C3%A9sum%C3%A9.pdf"),
        ("/out/a..b.md", text, "a..b.md", "a..b.md"),
        ("/out/page.html", bytes, "page.html", "page.html"),
        ("/out/image.svg", bytes, "image.svg", "image.svg"),
        ("/out/image.png", "image/png", "image.png", "image.png"),
        ("/out/app.js", bytes, "app.js", "app.js"),
        ("/out/changes.patch", text, "changes.patch", "changes.patch"),
    ];
    for (path, kind, ascii, whole) in cases {
        store.put_file("build-a", &file(path, "<script>alert(1)</script>", 0o644)).await.unwrap();
        let (headers, contents) = download(&node.routes, path).await;
        assert_eq!(contents, b"<script>alert(1)</script>");
        assert_eq!(headers[header::CONTENT_TYPE], kind, "{path}");
        let saved = format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{whole}");
        assert_eq!(headers[header::CONTENT_DISPOSITION], saved, "{path}");
        assert_eq!(headers["x-content-type-options"], "nosniff", "{path}");
    }
    for path in ["/out/../../etc/passwd", "/..", "out/report.txt", "/", "", "/out/a\nb", "/out/a\0"] {
        refused(&node.routes, &content(path), StatusCode::BAD_REQUEST, "bad-request").await;
    }
    refused(&node.routes, &format!("{FILES}/content"), StatusCode::BAD_REQUEST, "bad-request").await;
}

#[tokio::test(start_paused = true)]
async fn a_job_whose_actor_is_gone_still_has_its_files() {
    let store = MemoryOutputStore::new();
    let node = Node::running(Some(Arc::new(store.clone()))).await;
    node.fake.put_file("build-a", file("/out/report.txt", "all well", 0o644));
    node.exit().await;
    node.test.system().delete_actor(&Node::job()).await.unwrap();
    let elsewhere = node.elsewhere(Some(Arc::new(store.clone())));
    for routes in [&node.routes, &elsewhere] {
        let (_, list) = get(routes, FILES).await;
        assert_eq!((&list["items"][0]["path"], &list["complete"]), (&json!("/out/report.txt"), &json!(true)));
        assert_eq!(download(routes, "/out/report.txt").await.1, b"all well");
        refused(routes, &content("/out/none"), StatusCode::NOT_FOUND, "no-such-file").await;
        for path in [FILES.to_owned(), content("/out/report.txt")] {
            refused(routes, &path.replace("/a/", "/never/"), StatusCode::NOT_FOUND, "no-such-instance").await;
            refused(routes, &path.replace("ci.build", "ci.none"), StatusCode::NOT_FOUND, "no-such-type").await;
        }
    }
    let nothing_here = node.elsewhere(None);
    refused(&nothing_here, FILES, StatusCode::NOT_FOUND, "no-such-instance").await;
    // A log alone is something too: the job was there, and left no file.
    store.remove("build-a").await.unwrap();
    refused(&elsewhere, FILES, StatusCode::NOT_FOUND, "no-such-instance").await;
    let line = LogLine::new(cicada::time::from_micros(1_000_000), LogStream::Out, "one");
    let page = LogPage::new(vec![line], "1:1".parse().unwrap());
    store.append_logs("build-a", None, &page).await.unwrap();
    assert_eq!(get(&elsewhere, FILES).await.1, json!({"items": [], "complete": true, "stored": false}));
    refused(&elsewhere, &content("/out/report.txt"), StatusCode::NOT_FOUND, "no-such-file").await;
}

/// A name that another job's container took: what is stored under it is the other job's.
#[tokio::test(start_paused = true)]
async fn the_files_of_another_job_under_the_same_name_are_not_this_jobs() {
    let store = MemoryOutputStore::new();
    let node = Node::running(Some(Arc::new(store.clone()))).await;
    node.fake.remove("build-a").await.unwrap();
    node.fake.create(&ContainerSpec::new("build-a", "alpine:3")).await.unwrap(); // without the label of the job
    node.fake.start("build-a").await.unwrap();
    node.fake.exit_with("build-a", ContainerStatus::Exited { code: 0 });
    node.test.advance_time_by(5 * SECOND).await;
    store.put_file("build-a", &file("/out/secret.txt", "of the other", 0o644)).await.unwrap();
    let (_, job) = get(&node.routes, "/containers/ci.build/a").await;
    assert!(job["end"].is_object(), "{job}");
    assert_eq!(get(&node.routes, FILES).await.1["items"], json!([]));
    refused(&node.routes, &content("/out/secret.txt"), StatusCode::NOT_FOUND, "no-such-file").await;
}

/// The size of the large file: 64 MiB, the most that a job may leave by default.
const LARGE: usize = 64 * 1024 * 1024;

/// A file of 64 MiB comes in small parts, and the parts are read when they are asked for: bytes that change on the disk
/// after the first part arrive changed, so nothing had read them before.
async fn a_large_file_is_not_held(store: Arc<dyn OutputStore>, root: &Path) {
    let node = Node::running(Some(Arc::clone(&store))).await;
    let contents: Vec<u8> = (0..LARGE).map(|at| (at / 4096 % 251) as u8).collect();
    store.put_file("build-a", &file("/out/large.bin", contents.clone(), 0o644)).await.unwrap();

    let (status, headers, body) = ask(&node.routes, &content("/out/large.bin")).await;
    assert_eq!((status, &headers[header::CONTENT_LENGTH]), (StatusCode::OK, &LARGE.to_string().parse().unwrap()));
    let mut parts = body.into_data_stream();
    let first = parts.next().await.unwrap().unwrap();
    let mark = b"changed on the disk";
    let mut on_disk = OpenOptions::new().write(true).open(largest(root)).unwrap();
    on_disk.seek(SeekFrom::End(-(mark.len() as i64))).unwrap();
    on_disk.write_all(mark).unwrap();

    let (mut read, mut longest) = (first.len(), first.len());
    assert_eq!(first, contents[..first.len()]);
    let mut end = Vec::new();
    while let Some(part) = parts.next().await {
        let part = part.unwrap();
        longest = longest.max(part.len());
        let same = part.len().min((LARGE - mark.len()).saturating_sub(read));
        assert!(part[..same] == contents[read..read + same], "the bytes from {read}");
        end.extend_from_slice(&part[same..]);
        read += part.len();
    }
    assert_eq!((read, end.as_slice()), (LARGE, mark.as_slice()));
    assert!(longest <= 1024 * 1024, "a part of {longest} bytes");
}

/// The largest file under `root`.
fn largest(root: &Path) -> PathBuf {
    let mut found = (0, root.to_owned());
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().map(Result::unwrap) {
            let (path, metadata) = (entry.path(), entry.metadata().unwrap());
            match metadata.is_dir() {
                true => folders.push(path),
                false => found = found.max((metadata.len(), path)),
            }
        }
    }
    assert!(found.0 >= LARGE as u64, "{found:?}");
    found.1
}

#[tokio::test]
async fn a_file_of_64_mib_is_served_from_a_folder_without_holding_it() {
    let root = tempfile::tempdir().unwrap();
    a_large_file_is_not_held(Arc::new(FolderOutputStore::new(root.path())), root.path()).await;
}

#[tokio::test]
async fn a_file_of_64_mib_is_served_from_an_object_store_without_holding_it() {
    let root = tempfile::tempdir().unwrap();
    let objects = LocalFileSystem::new_with_prefix(root.path()).unwrap();
    a_large_file_is_not_held(Arc::new(ObjectOutputStore::new(Arc::new(objects), "outputs")), root.path()).await;
}

/// A file that gets shorter while it is read ends with an error, so that nobody takes the part for the whole.
#[tokio::test]
async fn a_file_that_is_cut_on_the_disk_ends_with_an_error() {
    let (folder, objects) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let on_disk = LocalFileSystem::new_with_prefix(objects.path()).unwrap();
    let stores: [(Arc<dyn OutputStore>, &Path); 2] = [
        (Arc::new(FolderOutputStore::new(folder.path())), folder.path()),
        (Arc::new(ObjectOutputStore::new(Arc::new(on_disk), "outputs")), objects.path()),
    ];
    for (store, root) in stores {
        store.put_file("build-a", &file("/out/large.bin", vec![1; LARGE], 0o644)).await.unwrap();
        let mut parts = store.open_file("build-a", "/out/large.bin").await.unwrap().unwrap().contents;
        let mut read = parts.next().await.unwrap().unwrap().len();
        OpenOptions::new().write(true).open(largest(root)).unwrap().set_len(LARGE as u64 / 2).unwrap();
        let rest = async {
            loop {
                match parts.next().await.expect("an error at the end") {
                    Ok(part) => read += part.len(),
                    Err(error) => break error,
                }
                // An endless row of parts that are ready would not let the time limit look.
                tokio::task::yield_now().await;
            }
        };
        let error = tokio::time::timeout(30 * SECOND, rest).await.expect("it ends");
        assert_eq!(error.kind, OutputErrorKind::Other, "{error}");
        assert!(read <= LARGE / 2 + 1024 * 1024, "{read}");
    }
}

/// A header that comes in several parts, and a file of nothing.
#[tokio::test]
async fn a_file_with_a_long_path_and_an_empty_file_are_served_from_an_object_store() {
    let root = tempfile::tempdir().unwrap();
    let on_disk = Arc::new(LocalFileSystem::new_with_prefix(root.path()).unwrap());
    let long = format!("/out/{}.txt", "a long folder/".repeat(2000));
    for objects in [on_disk as Arc<dyn cicada_containers::object_store::ObjectStore>, Arc::new(InMemory::new())] {
        let store = Arc::new(ObjectOutputStore::new(objects, "outputs"));
        let node = Node::running(Some(Arc::clone(&store) as Arc<dyn OutputStore>)).await;
        store.put_file("build-a", &file(&long, "deep", 0o644)).await.unwrap();
        store.put_file("build-a", &file("/out/empty", "", 0o600)).await.unwrap();
        assert_eq!(download(&node.routes, &long).await.1, b"deep");
        assert_eq!(download(&node.routes, "/out/empty").await.1, b"");
    }
}

/// What a store of a host does when its files are asked for; it has no `open_file` of its own unless it cuts one off.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    Work,
    Fail,
    Hang,
    CutOff,
    /// It takes no `/out/b.txt`.
    Refuse,
    /// The same, and then it does not say what it has.
    RefuseAndHang,
}

struct Hosts(MemoryOutputStore, Does);

impl Hosts {
    async fn answer(&self) -> Result<(), OutputError> {
        match self.1 {
            Does::Fail => Err(OutputError::new(OutputErrorKind::Other, "the bucket s3://secret is gone")),
            Does::Hang | Does::RefuseAndHang => std::future::pending().await,
            Does::Work | Does::CutOff | Does::Refuse => Ok(()),
        }
    }
}

#[async_trait]
impl OutputStore for Hosts {
    async fn log_end(&self, name: &str) -> Result<LogEnd, OutputError> {
        self.0.log_end(name).await
    }

    async fn append_logs(&self, name: &str, after: Option<&LogCursor>, page: &LogPage) -> Result<u64, OutputError> {
        self.0.append_logs(name, after, page).await
    }

    async fn read_logs(&self, name: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
        self.0.read_logs(name, from, limit).await
    }

    async fn put_file(&self, name: &str, file: &CopyFile) -> Result<(), OutputError> {
        if matches!(self.1, Does::Refuse | Does::RefuseAndHang) && file.path == "/out/b.txt" {
            return Err(OutputError::new(OutputErrorKind::Unavailable, "the store is down"));
        }
        self.0.put_file(name, file).await
    }

    async fn files(&self, name: &str) -> Result<Vec<StoredFile>, OutputError> {
        self.answer().await?;
        self.0.files(name).await
    }

    async fn read_file(&self, name: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        self.answer().await?;
        self.0.read_file(name, path).await
    }

    async fn open_file(&self, name: &str, path: &str) -> Result<Option<OpenFile>, OutputError> {
        let Some(file) = self.read_file(name, path).await? else { return Ok(None) };
        if self.1 != Does::CutOff {
            return Ok(Some(file.into()));
        }
        let lost = OutputError::new(OutputErrorKind::Unavailable, "the bucket s3://secret is gone");
        let parts = futures::stream::iter([Ok(file.contents[..3].to_vec()), Err(lost)]);
        Ok(Some(OpenFile::new(file.path, file.contents.len() as u64, file.mode, parts)))
    }

    async fn remove(&self, name: &str) -> Result<(), OutputError> {
        self.0.remove(name).await
    }
}

#[tokio::test(start_paused = true)]
async fn a_store_that_fails_or_hangs_is_a_503_and_a_lost_file_is_cut_short() {
    let store = MemoryOutputStore::new();
    let node = Node::running(Some(Arc::new(store.clone()))).await;
    store.put_file("build-a", &file("/out/report.txt", "all well", 0o644)).await.unwrap();
    let with = |does| node.elsewhere(Some(Arc::new(Hosts(store.clone(), does))));
    assert_eq!(download(&with(Does::Work), "/out/report.txt").await.1, b"all well");
    for does in [Does::Fail, Does::Hang] {
        for path in [FILES.to_owned(), content("/out/report.txt")] {
            let (status, problem) = get(&with(does), &path).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(problem["type"], "urn:cicada:problem:output-store-unavailable");
            assert!(!problem.to_string().contains("secret"), "{problem}");
        }
    }
    let (status, headers, body) = ask(&with(Does::CutOff), &content("/out/report.txt")).await;
    assert_eq!((status, &headers[header::CONTENT_LENGTH]), (StatusCode::OK, &"8".parse().unwrap()));
    let mut parts = body.into_data_stream();
    assert_eq!(parts.next().await.unwrap().unwrap(), "all");
    assert!(parts.next().await.unwrap().is_err(), "the server then breaks the connection off");
}
