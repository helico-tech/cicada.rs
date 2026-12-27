//! The log of a container job over the Rust client and the command `logs`, against the real container routes on the
//! fake runtime (ADR 0138). The crates of the client and of the commands cannot test this themselves: they may not
//! depend on `cicada-containers` (ADR 0056).

use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::time::Duration;

use cicada::ActorAddress;
use cicada::api::containers::{ContainerJobStatus, ContainerLogSource, ContainerLogStream};
use cicada::runtime::ActorSystem;
use cicada::store::Store;
use cicada_axum::actor_api;
use cicada_client::{ActorClient, ContainerLogEvent, ContainerLogQuery};
use cicada_containers::ErrorKind;
use cicada_containers::{
    ContainerActor, ContainerJobs, ContainerRoutes, ContainerRuntime, ContainerSettings, ContainerStatus, FakeRuntime,
    LogLine, LogStream, MemoryOutputStore, Method,
};
use futures::StreamExt;
use serde_json::{Value, json};

/// A node with the generic job on `fake`, and its URL. As on the stock server, no output is stored without `stores`.
async fn node(fake: &FakeRuntime, stores: bool) -> (ActorSystem, String) {
    let mut settings = ContainerSettings::new("job-").unwrap();
    settings.poll_interval = Duration::from_millis(50);
    let mut jobs = ContainerActor::generic(fake.clone(), settings);
    if stores {
        jobs = jobs.with_store(Arc::new(MemoryOutputStore::new()));
    }
    let routes = ContainerRoutes::new(fake.clone()).actor(&jobs);
    let system = ActorSystem::builder(Store::memory()).host(jobs).project(ContainerJobs).build();
    system.start().await.unwrap();
    let app = actor_api(system.clone()).merge(routes.build(system.clone()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (system, base)
}

/// Starts the job `key` and waits until its container runs.
async fn start(client: &ActorClient, fake: &FakeRuntime, key: &str) -> ActorAddress {
    let job = ActorAddress::parse(&format!("cicada.container/{key}")).unwrap();
    client.create_actor(&job, json!({"request": {"image": "alpine:3"}, "goal": "run"})).await.unwrap();
    client.send_message(&job, "Check", json!({}), Default::default()).await.unwrap();
    while fake.inspect(&format!("job-{key}")).await.unwrap() != ContainerStatus::Running {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    job
}

fn write(fake: &FakeRuntime, stream: LogStream, text: &str) {
    fake.push_log("job-a", LogLine::new(cicada::time::from_micros(1_765_533_600_000_000), stream, text));
}

/// `cicada-server logs <args>` on the server at `base`, in a process of its own.
fn command(base: &str, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_cicada-server"));
    command
        .arg("logs")
        .args(args)
        .args(["--server", base])
        .env_clear()
        .env("CICADA_CONFIG", "/nonexistent/config.toml");
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    command
}

async fn logs(base: &str, args: &[&str]) -> (String, String, i32) {
    let mut command = command(base, args);
    let output = tokio::task::spawn_blocking(move || command.output().unwrap()).await.unwrap();
    printed(output)
}

fn printed(output: Output) -> (String, String, i32) {
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (text(output.stdout), text(output.stderr), output.status.code().unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_client_and_the_command_print_and_follow_a_log() {
    let fake = FakeRuntime::new();
    let (system, base) = node(&fake, true).await;
    let client = ActorClient::new(&base);
    let job = start(&client, &fake, "a").await;
    write(&fake, LogStream::Out, "one \u{1b}[32mgreen\u{1b}[0m");
    write(&fake, LogStream::Err, "two");

    let page = client.read_container_log(&job, &ContainerLogQuery::new().limit(1)).await.unwrap().unwrap();
    assert_eq!((page.items.len(), page.source, page.ended), (1, ContainerLogSource::Container, false));
    let rest = ContainerLogQuery::new().after(page.next.unwrap());
    let page = client.read_container_log(&job, &rest).await.unwrap().unwrap();
    assert_eq!((page.items[0].text.as_str(), page.items[0].stream), ("two", Some(ContainerLogStream::Err)));
    assert_eq!(page.next, None);
    let absent = ActorAddress::parse("cicada.container/never").unwrap();
    assert!(client.read_container_log(&absent, &ContainerLogQuery::new()).await.unwrap().is_none());
    assert!(client.follow_container_log(&absent, &ContainerLogQuery::new()).await.unwrap().is_none());

    let (text, errors, code) = logs(&base, &["cicada.container/a"]).await;
    assert_eq!((text.as_str(), errors.as_str(), code), ("one \u{1b}[32mgreen\u{1b}[0m\ntwo\n", "", 0));
    let (text, _, _) = logs(&base, &["cicada.container/a", "--tail", "1", "-o", "wide"]).await;
    assert_eq!(text, "2025-12-12T10:00:00Z     err two\n");
    let (text, _, _) = logs(&base, &["cicada.container/a", "-o", "json"]).await;
    let lines: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!((lines.len(), &lines[1]["text"]), (2, &json!("two")));
    let (text, _, _) = logs(&base, &["cicada.container/a", "-o", "yaml"]).await;
    assert_eq!(text.matches("- text: ").count(), 2, "{text}");

    let mut following = client.follow_container_log(&job, &ContainerLogQuery::new().tail(1)).await.unwrap().unwrap();
    let mut process = command(&base, &["cicada.container/a", "-f"]).spawn().unwrap();
    // The first line that the process prints says that it follows.
    let mut stdout = std::io::BufReader::new(process.stdout.take().unwrap());
    let (first, stdout) = tokio::task::spawn_blocking(move || {
        let mut line = String::new();
        std::io::BufRead::read_line(&mut stdout, &mut line).unwrap();
        (line, stdout)
    })
    .await
    .unwrap();
    assert!(first.starts_with("one "), "{first}");
    write(&fake, LogStream::Out, "three");
    fake.exit_with("job-a", ContainerStatus::Exited { code: 3 });
    let mut lines = Vec::new();
    let end = loop {
        match following.next().await.unwrap().unwrap() {
            ContainerLogEvent::Line(line) => lines.push(line.text),
            ContainerLogEvent::End(end) => break end,
            _ => {}
        }
    };
    assert_eq!(lines, ["two", "three"]);
    assert_eq!((end.status, end.cut), (Some(ContainerJobStatus::Failed), false));
    assert!(following.next().await.is_none());
    let rest = tokio::task::spawn_blocking(move || std::io::read_to_string(stdout).unwrap()).await.unwrap();
    assert_eq!(rest, "two\nthree\n");
    let (_, errors, code) = printed(process.wait_with_output().unwrap());
    assert_eq!((errors.as_str(), code), ("", 0), "the end of the job is not one of the command");

    let (_, errors, code) = logs(&base, &["cicada.container/never"]).await;
    assert!(code == 1 && errors.contains("container job cicada.container/never not found"), "{code}: {errors}");
    let (_, errors, code) = logs(&base, &["cicada.container/a", "--tail", "0"]).await;
    assert!(code == 2 && errors.contains("1..=1000"), "{code}: {errors}");
    system.stop().await;
}

/// The command says on standard error what it cannot show.
#[tokio::test(flavor = "multi_thread")]
async fn the_command_says_that_there_is_no_log() {
    let fake = FakeRuntime::new();
    let (system, base) = node(&fake, true).await;
    let client = ActorClient::new(&base);
    fake.fail_always(Method::Create, ErrorKind::DaemonUnavailable);
    let job = ActorAddress::parse("cicada.container/a").unwrap();
    client.create_actor(&job, json!({"request": {"image": "alpine:3"}, "goal": "run"})).await.unwrap();
    let (text, errors, code) = logs(&base, &["cicada.container/a"]).await;
    assert!(
        text.is_empty() && code == 0 && errors.contains("the server has no log of the job yet"),
        "{code}: {errors}"
    );
    system.stop().await;
}

/// Without an output store only the last lines of an ended job are left, and the command says so, also when it follows.
#[tokio::test(flavor = "multi_thread")]
async fn the_command_says_that_only_the_last_lines_are_left() {
    let fake = FakeRuntime::new();
    let (system, base) = node(&fake, false).await;
    start(&ActorClient::new(&base), &fake, "a").await;
    (0..500).for_each(|n| write(&fake, LogStream::Out, &n.to_string()));
    fake.exit_with("job-a", ContainerStatus::Exited { code: 0 });
    while fake.inspect("job-a").await.unwrap() != ContainerStatus::Missing {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    for args in [&["cicada.container/a"][..], &["cicada.container/a", "-f"], &["cicada.container/a", "--tail", "300"]] {
        let (text, errors, code) = logs(&base, args).await;
        assert_eq!((text.lines().count(), text.lines().next(), code), (200, Some("300"), 0), "{args:?}");
        assert_eq!(
            errors,
            "lines before the first one can be missing: the server has only the last lines, from the job's end\n",
            "{args:?}"
        );
    }
    let (text, errors, code) = logs(&base, &["cicada.container/a", "--tail", "2"]).await;
    assert_eq!((text.as_str(), errors.as_str(), code), ("498\n499\n", "", 0), "these are the lines that it asked for");
    system.stop().await;
}

/// `cicada logs … | head` has what it wants, and is no error.
#[tokio::test(flavor = "multi_thread")]
async fn a_reader_that_has_enough_ends_the_command() {
    let fake = FakeRuntime::new();
    let (system, base) = node(&fake, true).await;
    start(&ActorClient::new(&base), &fake, "a").await;
    (0..2000).for_each(|n| write(&fake, LogStream::Out, &n.to_string()));
    for args in [&["cicada.container/a"][..], &["cicada.container/a", "-f"], &["cicada.container/a", "-o", "yaml"]] {
        let mut process = command(&base, args).spawn().unwrap();
        drop(process.stdout.take());
        let ended = tokio::task::spawn_blocking(move || process.wait_with_output().unwrap()).await.unwrap();
        let (_, errors, code) = printed(ended);
        assert_eq!((errors.as_str(), code), ("", 0), "{args:?}");
    }
    system.stop().await;
}
