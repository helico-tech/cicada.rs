//! The stored files of a container job over the Rust client and the commands `get files` and `download`, against the
//! real container routes on the fake runtime (ADR 0141). The crates of the client and of the commands cannot test this
//! themselves: they may not depend on `cicada-containers` (ADR 0056).

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use cicada::ActorAddress;
use cicada::runtime::ActorSystem;
use cicada::store::Store;
use cicada_axum::actor_api;
use cicada_client::{ActorClient, ClientError};
use cicada_containers::{
    ContainerActor, ContainerJob, ContainerRoutes, ContainerRuntime, ContainerSettings, ContainerSpec, ContainerStatus,
    CopyFile, FakeRuntime, MemoryOutputStore, Outputs,
};
use serde_json::{Value, json};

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

/// A node with the job `ci.build/a`, whose container runs and has `files`, and the node's URL.
async fn node(fake: &FakeRuntime, stores: bool, files: &[(&str, &[u8])]) -> (ActorSystem, String) {
    let mut settings = ContainerSettings::new("build-").unwrap();
    settings.poll_interval = Duration::from_millis(50);
    let mut builds = ContainerActor::new(Build, Arc::new(fake.clone()), settings);
    if stores {
        builds = builds.with_store(Arc::new(MemoryOutputStore::new()));
    }
    let routes = ContainerRoutes::new(fake.clone()).actor(&builds);
    let system = ActorSystem::builder(Store::memory()).host(builds).build();
    system.start().await.unwrap();
    let app = actor_api(system.clone()).merge(routes.build(system.clone()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let client = ActorClient::new(&base);
    client.create_actor(&job(), json!({"request": {}, "goal": "run"})).await.unwrap();
    client.send_message(&job(), "Check", json!({}), Default::default()).await.unwrap();
    wait_for(fake, ContainerStatus::Running).await;
    files.iter().for_each(|(path, contents)| fake.put_file("build-a", CopyFile::new(*path, *contents)));
    (system, base)
}

fn job() -> ActorAddress {
    ActorAddress::parse("ci.build/a").unwrap()
}

async fn wait_for(fake: &FakeRuntime, status: ContainerStatus) {
    while fake.inspect("build-a").await.unwrap() != status {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Ends the container, and waits until its files are stored and it is gone.
async fn exit(fake: &FakeRuntime) {
    fake.exit_with("build-a", ContainerStatus::Exited { code: 0 });
    wait_for(fake, ContainerStatus::Missing).await;
}

/// What `cicada-server <args>` prints in the folder `at`, on the server at `base`: standard output and error, and its
/// code.
async fn run(base: &str, at: &Path, args: &[&str]) -> (Vec<u8>, String, i32) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cicada-server"));
    command.args(args).args(["--server", base]).current_dir(at);
    command.env_clear().env("CICADA_CONFIG", "/nonexistent/config.toml");
    let output = tokio::task::spawn_blocking(move || command.output().unwrap()).await.unwrap();
    (output.stdout, String::from_utf8(output.stderr).unwrap(), output.status.code().unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_client_and_the_commands_list_and_save_the_files_of_a_job() {
    let fake = FakeRuntime::new();
    let bytes = vec![0xff; 3_000_000];
    let (system, base) =
        node(&fake, true, &[("/out/report.txt", b"all well\n"), ("/out/a \"b\" é.bin", bytes.as_slice())]).await;
    let client = ActorClient::new(&base);
    let folder = tempfile::tempdir().unwrap();
    let at = folder.path();

    let list = client.list_container_files(&job()).await.unwrap().unwrap();
    assert_eq!((list.items.len(), list.complete, list.stored), (0, false, true));
    let (text, errors, code) = run(&base, at, &["get", "files", "ci.build/a"]).await;
    assert_eq!((text.as_slice(), code), (&b"PATH  SIZE  MODE\n"[..], 0));
    assert_eq!(errors, "the job has not ended, and its files are stored at its end\n");

    exit(&fake).await;
    let list = client.list_container_files(&job()).await.unwrap().unwrap();
    assert_eq!((list.items.len(), list.complete, list.stored), (2, true, true));
    let odd = &list.items[0];
    assert_eq!((odd.path.as_str(), odd.size), ("/out/a \"b\" é.bin", 3_000_000));
    let file = client.download_container_file(&job(), &odd.path).await.unwrap().unwrap();
    assert_eq!(file.size(), Some(odd.size));
    assert!(file.bytes().await.unwrap() == bytes);
    assert!(client.download_container_file(&job(), "/out/none").await.unwrap().is_none());
    let never = ActorAddress::parse("ci.build/never").unwrap();
    assert!(client.list_container_files(&never).await.unwrap().is_none());
    assert!(client.download_container_file(&never, "/out/report.txt").await.unwrap().is_none());
    let refused = client.download_container_file(&job(), "/out/../x").await.unwrap_err();
    assert!(matches!(&refused, ClientError::Api(problem) if problem.status == 400), "{refused}");

    let (text, errors, code) = run(&base, at, &["get", "files", "ci.build/a"]).await;
    let table = "PATH              SIZE     MODE\n/out/a \"b\" é.bin  3000000  0644\n/out/report.txt   9        0644\n";
    assert_eq!((String::from_utf8(text).unwrap().as_str(), errors.as_str(), code), (table, "", 0));
    let (text, _, _) = run(&base, at, &["get", "files", "ci.build/a", "-o", "json"]).await;
    let files: Value = serde_json::from_slice(&text).unwrap();
    assert_eq!(files[1], json!({"path": "/out/report.txt", "size": 9, "mode": 0o644}));

    // Under its own name in the current folder, and never over a file that is there.
    let report = ["download", "ci.build/a", "/out/report.txt"];
    let (text, errors, code) = run(&base, at, &report).await;
    assert_eq!((text.as_slice(), errors.as_str(), code), (&b"saved report.txt (9 bytes)\n"[..], "", 0));
    assert_eq!(std::fs::read(at.join("report.txt")).unwrap(), b"all well\n");
    std::fs::write(at.join("report.txt"), "mine").unwrap();
    let (_, errors, code) = run(&base, at, &report).await;
    assert!(code == 1 && errors.contains("report.txt is there already; --force replaces it"), "{code}: {errors}");
    assert_eq!(std::fs::read(at.join("report.txt")).unwrap(), b"mine");
    assert_eq!(run(&base, at, &[&report[..], &["--force"]].concat()).await.2, 0);
    assert_eq!(std::fs::read(at.join("report.txt")).unwrap(), b"all well\n");

    // Into a folder, to a name, and to standard output.
    std::fs::create_dir(at.join("sub")).unwrap();
    let odd = ["download", "ci.build/a", "/out/a \"b\" é.bin", "--to"];
    let (text, _, code) = run(&base, at, &[&odd[..], &["sub", "-o", "json"]].concat()).await;
    let saved: Value = serde_json::from_slice(&text).unwrap();
    let to = "sub/a \"b\" é.bin";
    assert_eq!((saved, code), (json!({"path": "/out/a \"b\" é.bin", "size": 3_000_000, "savedTo": to}), 0));
    assert!(std::fs::read(at.join(to)).unwrap() == bytes);
    assert_eq!(run(&base, at, &[&odd[..], &["sub/other.bin"]].concat()).await.2, 0);
    assert!(std::fs::read(at.join("sub/other.bin")).unwrap() == bytes);
    let (text, errors, code) = run(&base, at, &[&odd[..], &["-"]].concat()).await;
    assert!(text == bytes && errors.is_empty() && code == 0, "{code}: {errors}");

    for (args, why) in [
        (["ci.build/a", "/out/none"], "file /out/none of container job ci.build/a not found"),
        (["ci.build/never", "/out/a.txt"], "file /out/a.txt of container job ci.build/never not found"),
        (["ci.build/a", "/"], "/ names no file"),
        (["ci.build/a", "out/none"], "path: "),
    ] {
        let (_, errors, code) = run(&base, at, &[&["download"][..], &args].concat()).await;
        assert!(code == 1 && errors.contains(why), "{code}: {errors}");
    }
    let (_, errors, code) = run(&base, at, &["get", "files", "ci.build/never"]).await;
    assert!(code == 1 && errors.contains("container job ci.build/never not found"), "{code}: {errors}");
    let mut left: Vec<_> = std::fs::read_dir(at).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    left.sort();
    assert_eq!(left, ["report.txt", "sub"], "a download that failed leaves nothing");
    system.stop().await;
}

/// Ctrl-C in the middle of a download: the part of the file goes too.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_download_leaves_nothing() {
    use axum::body::Body;
    use futures::StreamExt;

    let slow = async || {
        let first = futures::stream::iter([Ok::<_, std::io::Error>("one")]);
        Body::from_stream(first.chain(futures::stream::pending()))
    };
    let routes = axum::Router::new().route("/containers/{type}/{key}/files/content", axum::routing::get(slow));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });

    let folder = tempfile::tempdir().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_cicada-server"));
    command.args(["download", "ci.build/a", "/out/a.txt", "--server", &base]).current_dir(folder.path());
    command.env_clear().env("CICADA_CONFIG", "/nonexistent/config.toml").stderr(std::process::Stdio::piped());
    let process = command.spawn().unwrap();
    let parts = || std::fs::read_dir(folder.path()).unwrap().map(|entry| entry.unwrap().path());
    while !parts().any(|part| std::fs::read(part).is_ok_and(|text| text == b"one")) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(Command::new("kill").args(["-INT", &process.id().to_string()]).status().unwrap().success());
    let output = tokio::task::spawn_blocking(move || process.wait_with_output().unwrap()).await.unwrap();
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.code() == Some(1) && errors.contains("a.txt is not saved: interrupted"), "{errors}");
    assert_eq!(parts().count(), 0);
}

/// As on the stock server, which has no output store.
#[tokio::test(flavor = "multi_thread")]
async fn the_command_says_that_no_files_are_kept() {
    let fake = FakeRuntime::new();
    let (system, base) = node(&fake, false, &[("/out/report.txt", b"all well")]).await;
    exit(&fake).await;
    let (_, errors, code) = run(&base, Path::new("/"), &["get", "files", "ci.build/a"]).await;
    assert!(code == 0 && errors.starts_with("no files of the job are kept: "), "{code}: {errors}");
    system.stop().await;
}
